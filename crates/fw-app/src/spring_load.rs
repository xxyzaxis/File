use gpui::{App, DragMoveEvent, EntityId, ExternalPaths, Global, Hsla, Window};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
	List(EntityId),
	Tree(EntityId, usize),
	Crumb(EntityId, usize),
	Sidebar(EntityId, usize),
}

pub const SPRING_DELAY: Duration = Duration::from_millis(700);

const CUE_FRAME: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct SpringMachine {
	rest: Option<Rest>,
	epoch: u64,
}

struct Rest {
	slot: Slot,
	target: PathBuf,
	since: Instant,
	anchor: (f32, f32),
	fired: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Over {
	Same,
	Armed(u64),
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Tick {
	Fire,
	Wait(Duration),
	Stop,
}

pub(crate) fn same_path(A: &Path, B: &Path) -> bool {

	let mut Ca = A.components();
	let mut Cb = B.components();
	loop {
		match (Ca.next(), Cb.next()) {
			(Some(X), Some(Y)) if X.as_os_str().eq_ignore_ascii_case(Y.as_os_str()) => {}
			(None, None) => return true,
			_ => return false,
		}
	}

}

fn is_same_or_descendant(Dir: &Path, Ancestor: &Path) -> bool {

	let mut Anc = Ancestor.components().peekable();
	if Anc.peek().is_none() {
		return false;
	}
	let mut D = Dir.components();
	for A in Anc {
		match D.next() {
			Some(c) if c.as_os_str().eq_ignore_ascii_case(A.as_os_str()) => {}
			_ => return false,
		}
	}
	true

}

pub(crate) fn can_open(Sources: &[PathBuf], Target: &Path) -> bool {
	!Sources.is_empty() && !Sources.iter().any(|S| is_same_or_descendant(Target, S))
}

impl SpringMachine {
	pub(crate) fn over(&mut self, slot: Slot, Target: &Path, Pos: (f32, f32), Now: Instant) -> Over {

		if let Some(R) = self.rest.as_mut()
			&& R.slot == slot
			&& same_path(&R.target, Target)
		{
			let (Dx, Dy) = (Pos.0 - R.anchor.0, Pos.1 - R.anchor.1);
			if Dx * Dx + Dy * Dy <= 6.0f32 * 6.0f32 {
				return Over::Same;
			}
			R.since = Now;
			R.anchor = Pos;
			if std::mem::take(&mut R.fired) {
				self.epoch += 1;
				return Over::Armed(self.epoch);
			}
			return Over::Same;
		}
		self.epoch += 1;
		self.rest = Some(Rest { slot, target: Target.to_path_buf(), since: Now, anchor: Pos, fired: false });
		Over::Armed(self.epoch)

	}

	pub(crate) fn leave(&mut self, slot: Slot, Target: &Path) {
		if self.rest.as_ref().is_some_and(|R| R.slot == slot && same_path(&R.target, Target)) {
			self.end();
		}
	}

	pub fn end(&mut self) {

		self.rest = None;
		self.epoch += 1;

	}

	pub fn tick(&mut self, Epoch: u64, Now: Instant) -> Tick {

		if Epoch != self.epoch {
			return Tick::Stop;
		}
		let Some(R) = self.rest.as_mut().filter(|R| !R.fired) else { return Tick::Stop };
		let Elapsed = Now.saturating_duration_since(R.since);
		if Elapsed >= SPRING_DELAY {
			R.fired = true;
			Tick::Fire
		} else {
			Tick::Wait(SPRING_DELAY - Elapsed)
		}

	}

	pub(crate) fn progress(&self, slot: Slot, Target: &Path, Now: Instant) -> Option<f32> {

		let R = self.rest.as_ref().filter(|R| !R.fired && R.slot == slot && same_path(&R.target, Target))?;
		Some((Now.saturating_duration_since(R.since).as_secs_f32() / SPRING_DELAY.as_secs_f32()).min(1.))

	}
}

#[derive(Default)]
struct SpringGlobal(SpringMachine);

impl Global for SpringGlobal {}

pub(crate) fn active_cue(slot: Slot, Target: &Path, Accent: Hsla, Cx: &App) -> Option<Hsla> {
	Cx.try_global::<SpringGlobal>()
		.and_then(|G| G.0.progress(slot, Target, Instant::now()))
		.map(|T| Accent.opacity(0.12 + 0.38 * T))
}

pub(crate) fn cue(slot: Slot, Target: &Path, Base: Hsla, Accent: Hsla, Cx: &App) -> Hsla {
	active_cue(slot, Target, Accent, Cx).unwrap_or(Base)
}

pub(crate) fn hover<F>(slot: Slot, Target: &Path, Ev: &DragMoveEvent<ExternalPaths>, Inside: bool, window: &mut Window, Cx: &mut App, Open: &F)
where
	F: Fn(&mut Window, &mut App) + Clone + 'static,
{

	if !Cx.global::<crate::settings::Settings>().spring_folders {
		return;
	}
	if !Inside {
		if Cx.has_global::<SpringGlobal>() {
			Cx.global_mut::<SpringGlobal>().0.leave(slot, Target);
		}
		return;
	}
	let Sources = Ev.drag(Cx).paths();
	if !can_open(Sources, Target) {
		return;
	}
	let Pos = Ev.event.position;
	let armed = Cx.default_global::<SpringGlobal>().0.over(slot, Target, (f32::from(Pos.x), f32::from(Pos.y)), Instant::now());
	let Over::Armed(Epoch) = armed else { return };
	let Open = Open.clone();
	window
		.spawn(Cx, async move |Cx| {
			let mut Wait = CUE_FRAME;
			loop {
				Cx.background_executor().timer(Wait).await;
				let Step = Cx.update(|window, Cx| {
					let Dragging = Cx.has_active_drag();
					let Machine = &mut Cx.default_global::<SpringGlobal>().0;
					let T = if Dragging {
						Machine.tick(Epoch, Instant::now())
					} else {
						Machine.end();
						Tick::Stop
					};
					if T == Tick::Fire {
						Open(window, Cx);
					}
					window.refresh();
					T
				});
				match Step {
					Ok(Tick::Wait(D)) => Wait = D.min(CUE_FRAME),
					_ => break,
				}
			}
		})
		.detach();

}

#[cfg(test)]
mod tests {
	use super::*;

	fn at(Ms: u64, Base: Instant) -> Instant {
		Base + Duration::from_millis(Ms)
	}

	fn armed(O: Over) -> u64 {
		match O {
			Over::Armed(E) => E,
			Over::Same => panic!("expected a new rest"),
		}
	}

	fn list_slot(Id: u64) -> Slot {
		Slot::List(EntityId::from(Id))
	}

	#[test]
	fn fires_after_the_delay_on_the_same_target() {

		let (mut M, T0, S) = (SpringMachine::default(), Instant::now(), list_slot(1));
		let E = armed(M.over(S, Path::new(r"C:\a"), (10., 10.), T0));
		assert!(matches!(M.tick(E, at(100, T0)), Tick::Wait(_)));
		assert_eq!(M.over(S, Path::new(r"C:\a"), (12., 11.), at(300, T0)), Over::Same);
		assert_eq!(M.tick(E, at(700, T0)), Tick::Fire);

	}

	#[test]
	fn a_new_target_starts_the_wait_again_and_ends_the_old_timer() {

		let (mut M, T0, S) = (SpringMachine::default(), Instant::now(), list_slot(1));
		let E1 = armed(M.over(S, Path::new(r"C:\a"), (10., 10.), T0));
		let E2 = armed(M.over(S, Path::new(r"C:\b"), (10., 10.), at(500, T0)));
		assert_eq!(M.tick(E1, at(700, T0)), Tick::Stop, "the first folder's timer is dead");
		assert!(matches!(M.tick(E2, at(900, T0)), Tick::Wait(_)), "the second has waited only 400 ms");
		assert_eq!(M.tick(E2, at(1200, T0)), Tick::Fire);

	}

	#[test]
	fn a_big_move_on_the_same_target_waits_again_but_a_small_one_does_not() {

		let (mut M, T0, S) = (SpringMachine::default(), Instant::now(), list_slot(1));
		let E = armed(M.over(S, Path::new(r"C:\a"), (0., 0.), T0));
		assert_eq!(M.over(S, Path::new(r"C:\a"), (3., 3.), at(400, T0)), Over::Same);
		assert_eq!(M.over(S, Path::new(r"C:\a"), (30., 0.), at(500, T0)), Over::Same);
		assert!(matches!(M.tick(E, at(700, T0)), Tick::Wait(_)));
		assert_eq!(M.tick(E, at(1200, T0)), Tick::Fire);

	}

	#[test]
	fn it_does_not_fire_twice_for_the_same_rest() {

		let (mut M, T0, S) = (SpringMachine::default(), Instant::now(), list_slot(1));
		let E = armed(M.over(S, Path::new(r"C:\a"), (0., 0.), T0));
		assert_eq!(M.tick(E, at(700, T0)), Tick::Fire);
		assert_eq!(M.tick(E, at(1400, T0)), Tick::Stop);
		assert_eq!(M.over(S, Path::new(r"C:\a"), (1., 1.), at(1500, T0)), Over::Same);
		let E2 = armed(M.over(S, Path::new(r"C:\a"), (40., 40.), at(1600, T0)));
		assert_ne!(E, E2);
		assert_eq!(M.tick(E2, at(2300, T0)), Tick::Fire);

	}

	#[test]
	fn leaving_or_ending_the_drag_cancels() {

		let (mut M, T0, S) = (SpringMachine::default(), Instant::now(), list_slot(1));
		let E = armed(M.over(S, Path::new(r"C:\a"), (0., 0.), T0));
		M.leave(S, Path::new(r"C:\other"));
		assert!(matches!(M.tick(E, at(100, T0)), Tick::Wait(_)), "another target's leave is not ours");
		M.leave(S, Path::new(r"c:\A"));
		assert_eq!(M.tick(E, at(700, T0)), Tick::Stop);
		let E = armed(M.over(S, Path::new(r"C:\a"), (0., 0.), at(800, T0)));
		M.end();
		assert_eq!(M.tick(E, at(1600, T0)), Tick::Stop);
		assert_eq!(M.progress(S, Path::new(r"C:\a"), at(1600, T0)), None);

	}

	#[test]
	fn progress_grows_to_one_for_the_waited_folder_only() {

		let (mut M, T0, S) = (SpringMachine::default(), Instant::now(), list_slot(1));
		M.over(S, Path::new(r"C:\a"), (0., 0.), T0);
		let Half = M.progress(S, Path::new(r"C:\a"), at(350, T0)).unwrap();
		assert!((Half - 0.5).abs() < 0.01);
		assert_eq!(M.progress(S, Path::new(r"C:\a"), at(5000, T0)), Some(1.));
		assert_eq!(M.progress(S, Path::new(r"C:\b"), at(350, T0)), None);

	}

	#[test]
	fn off_hover_copies_of_the_same_folder_do_not_cancel_the_active_rest() {

		let (mut M, T0) = (SpringMachine::default(), Instant::now());
		let Downloads = Path::new(r"C:\Users\me\Downloads");
		let List = Slot::List(EntityId::from(1u64));
		let OtherPane = Slot::List(EntityId::from(2u64));
		let SidebarPin = Slot::Sidebar(EntityId::from(3u64), 1);
		let SidebarDrive = Slot::Sidebar(EntityId::from(3u64), 7);
		let TreeRow = Slot::Tree(EntityId::from(4u64), 12);
		let Crumb = Slot::Crumb(EntityId::from(3u64), 2);

		let E = armed(M.over(List, Downloads, (120., 80.), T0));

		for Other in [OtherPane, SidebarPin, SidebarDrive, TreeRow, Crumb] {
			M.leave(Other, Downloads);
		}

		let Half = M.progress(List, Downloads, at(350, T0)).unwrap();
		assert!((Half - 0.5).abs() < 0.01);
		assert_eq!(M.progress(SidebarPin, Downloads, at(350, T0)), None);
		assert_eq!(M.progress(TreeRow, Downloads, at(350, T0)), None);
		assert_eq!(M.tick(E, at(700, T0)), Tick::Fire);

	}

	#[test]
	fn moving_directly_between_two_copies_of_the_same_folder_works_in_either_dispatch_order() {

		let (mut M, T0) = (SpringMachine::default(), Instant::now());
		let Downloads = Path::new(r"C:\Users\me\Downloads");
		let List = Slot::List(EntityId::from(1u64));
		let Sidebar = Slot::Sidebar(EntityId::from(2u64), 0);

		let E1 = armed(M.over(List, Downloads, (300., 80.), T0));
		let E2 = armed(M.over(Sidebar, Downloads, (40., 80.), at(200, T0)));
		M.leave(List, Downloads);
		assert_eq!(M.tick(E1, at(700, T0)), Tick::Stop);
		assert_eq!(M.tick(E2, at(900, T0)), Tick::Fire);

		let DrivePin = Slot::Sidebar(EntityId::from(2u64), 2);
		let DriveRow = Slot::Sidebar(EntityId::from(2u64), 9);
		let E3 = armed(M.over(DrivePin, Path::new(r"C:\"), (40., 120.), at(1000, T0)));
		M.leave(DriveRow, Path::new(r"C:\"));
		assert_eq!(M.tick(E3, at(1700, T0)), Tick::Fire);

	}

	#[test]
	fn can_return_to_origin_folder_but_never_into_a_dragged_folder_or_its_child() {

		let Root = PathBuf::from("root");
		let Downloads = Root.join("Downloads");
		let File = Downloads.join("archive.zip");
		let Sub = Downloads.join("Sub");
		let Inner = Sub.join("Inner");
		let Sibling = Root.join("Downloads2");

		assert!(can_open(std::slice::from_ref(&File), &Downloads), "a file's origin folder can be spring-opened again");
		assert!(can_open(std::slice::from_ref(&File), &Root), "an ancestor of the origin folder can be spring-opened");
		assert!(can_open(std::slice::from_ref(&Sub), &Downloads), "a dragged folder's parent can be spring-opened again");
		assert!(can_open(std::slice::from_ref(&Downloads), &Sibling), "a sibling sharing a name prefix is not a descendant");

		assert!(!can_open(std::slice::from_ref(&Downloads), &Downloads));
		assert!(!can_open(std::slice::from_ref(&Downloads), &Sub));
		assert!(!can_open(std::slice::from_ref(&Downloads), &Inner));
		assert!(!can_open(&[File, Sub.clone()], &Inner), "if any dragged item is an ancestor, refuse");
		assert!(!can_open(&[], &Downloads), "empty drag never opens");

	}

	#[cfg(windows)]
	#[test]
	fn windows_paths_match_case_insensitively_and_ignore_trailing_slash() {

		let File = vec![PathBuf::from(r"F:\Downloads\clip.mp4")];
		let Folder = vec![PathBuf::from(r"F:\Downloads\Photos")];
		assert!(can_open(&File, Path::new(r"f:\downloads")));
		assert!(can_open(&File, Path::new(r"F:\Downloads\")));
		assert!(can_open(&File, Path::new(r"F:\")));
		assert!(!can_open(&Folder, Path::new(r"f:\downloads\photos")));
		assert!(!can_open(&Folder, Path::new(r"f:\downloads\photos\2026")));
		assert!(same_path(Path::new(r"F:\Downloads"), Path::new(r"f:\downloads\")));

	}
}
