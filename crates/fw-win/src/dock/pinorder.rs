use std::path::Path;

use super::model::DockApp;
use super::ownpins::{OwnPin, PinFile, pin_from_app};

#[derive(Clone, Debug)]
pub enum Placed {
	Existing(usize),
	New(Box<DockApp>),
}

fn same_name(a: &str, b: &str) -> bool {
	a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl PinFile {
	pub fn apply_order(&mut self, Placed: &[Placed], Before: &[String], Exists: impl Fn(&Path) -> bool) -> bool {

		let Alive = self.alive_indices(Exists);
		if Alive.len() != Before.len() || Alive.iter().zip(Before).any(|(&I, Name)| !same_name(&self.pins[I].name, Name)) {
			return false;
		}
		let mut Work = self.clone();
		let mut At: Vec<usize> = Vec::with_capacity(Placed.len());
		for P in Placed {
			let I = match P {
				Placed::Existing(N) => match Alive.get(*N) {
					Some(&I) => I,
					None => return false,
				},
				Placed::New(App) if self.has_screen(App) => return false,
				Placed::New(App) => match pin_from_app(App) {
					Some(Pin) => {
						Work.pins.push(Pin);
						Work.pins.len() - 1
					}
					None => return false,
				},
			};
			if At.contains(&I) {
				return false;
			}
			At.push(I);
		}
		let mut Slots = At.clone();
		Slots.sort_unstable();
		let mut Pins: Vec<OwnPin> = Work.pins.clone();
		for (Slot, &From) in Slots.iter().zip(&At) {
			Pins[*Slot] = Work.pins[From].clone();
		}
		if Pins == self.pins {
			return false;
		}
		self.pins = Pins;
		true

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::model::{IconSource, Launch};
	use std::path::PathBuf;

	fn app(Name: &str, Pinned: bool) -> DockApp {

		let Exe = format!(r"C:\apps\{}.exe", Name.to_lowercase());
		DockApp { key: Exe.to_lowercase(), name: Name.into(), pinned: Pinned, launch: Some(Launch::Exe { path: PathBuf::from(&Exe), args: String::new() }), icon: IconSource::File(PathBuf::from(Exe)), windows: vec![], active: false }

	}

	fn file(Names: &[&str]) -> PinFile {
		PinFile { version: 1, seeded: true, pins: Names.iter().map(|N| pin_from_app(&app(N, true)).unwrap()).collect(), left: Vec::new() }
	}

	fn names(F: &PinFile) -> Vec<String> {
		F.pins.iter().map(|P| P.name.clone()).collect()
	}

	fn every(_: &Path) -> bool {
		true
	}

	fn shown_names(F: &PinFile, Exists: impl Fn(&Path) -> bool) -> Vec<String> {
		F.alive(Exists).into_iter().map(|P| P.name).collect()
	}

	fn existing(Order: &[usize]) -> Vec<Placed> {
		Order.iter().map(|&I| Placed::Existing(I)).collect()
	}

	fn reorder(F: &mut PinFile, Order: &[usize]) -> bool {

		let Before = shown_names(F, every);
		F.apply_order(&existing(Order), &Before, every)

	}

	fn strings(V: &[&str]) -> Vec<String> {
		V.iter().map(|S| S.to_string()).collect()
	}

	#[test]
	fn a_reorder_writes_the_shown_pins_in_their_new_order() {

		let mut F = file(&["A", "B", "C"]);
		assert!(reorder(&mut F, &[2, 0, 1]));
		assert_eq!(names(&F), ["C", "A", "B"]);

	}

	#[test]
	fn the_same_order_changes_nothing() {

		let mut F = file(&["A", "B", "C"]);
		assert!(!reorder(&mut F, &[0, 1, 2]));
		assert_eq!(names(&F), ["A", "B", "C"]);

	}

	#[test]
	fn a_pin_the_island_does_not_show_keeps_its_place() {

		let mut F = file(&["A", "H", "B", "C"]);
		let Exists = |P: &Path| !P.ends_with("h.exe");
		let Before = shown_names(&F, Exists);
		assert_eq!(Before, ["A", "B", "C"]);
		assert!(F.apply_order(&existing(&[2, 1, 0]), &Before, Exists));
		assert_eq!(names(&F), ["C", "H", "B", "A"], "the hidden pin stays second");

	}

	#[test]
	fn a_running_app_dropped_among_the_pinned_is_pinned_there() {

		let New = || Placed::New(Box::new(app("New", false)));
		let mut F = file(&["A", "B"]);
		let Before = shown_names(&F, every);
		assert!(F.apply_order(&[Placed::Existing(0), New(), Placed::Existing(1)], &Before, every));
		assert_eq!(names(&F), ["A", "New", "B"]);
		let mut F = file(&["A", "B"]);
		assert!(F.apply_order(&[New(), Placed::Existing(0), Placed::Existing(1)], &Before, every));
		assert_eq!(names(&F), ["New", "A", "B"]);

	}

	#[test]
	fn a_new_pin_goes_among_the_shown_ones_and_leaves_the_hidden_ones_alone() {

		let mut F = file(&["H", "A", "B"]);
		let Exists = |P: &Path| !P.ends_with("h.exe");
		let Before = shown_names(&F, Exists);
		assert!(F.apply_order(&[Placed::New(Box::new(app("New", false))), Placed::Existing(0), Placed::Existing(1)], &Before, Exists));
		assert_eq!(names(&F), ["H", "New", "A", "B"]);

	}

	#[test]
	fn an_app_that_cannot_be_started_is_not_pinned_and_nothing_changes() {

		let mut F = file(&["A", "B"]);
		let mut Stuck = app("Stuck", false);
		Stuck.launch = None;
		let Before = shown_names(&F, every);
		assert!(!F.apply_order(&[Placed::New(Box::new(Stuck)), Placed::Existing(0), Placed::Existing(1)], &Before, every));
		assert_eq!(names(&F), ["A", "B"]);

	}

	#[test]
	fn an_app_whose_pin_is_another_screens_is_not_pinned_a_second_time_by_a_drop() {

		let mut F = file(&["A", "B"]);
		F.pins[1].screen = Some("left".into());
		let Before = shown_names(&F, every);
		let drop = |a: DockApp| [Placed::New(Box::new(a)), Placed::Existing(0), Placed::Existing(1)];
		assert!(!F.apply_order(&drop(app("B", false)), &Before, every));
		assert_eq!(names(&F), ["A", "B"]);
		let mut Site = app("B", false);
		(Site.key, Site.name) = ("b._crx_abc".into(), "Site".into());
		Site.launch = Some(Launch::Exe { path: PathBuf::from(r"C:\apps\b.exe"), args: "--app-id=abc".into() });
		assert!(F.apply_order(&drop(Site), &Before, every));
		assert_eq!(names(&F), ["Site", "A", "B"]);

	}

	#[test]
	fn a_reorder_keeps_every_pins_screen() {

		let mut F = file(&["A", "B", "C"]);
		(F.pins[1].screen, F.pins[2].screen) = (Some("left".into()), Some("gone".into()));
		assert!(reorder(&mut F, &[2, 0, 1]));
		assert_eq!(F.pins.iter().map(|p| (p.name.as_str(), p.screen.as_deref())).collect::<Vec<_>>(), [("C", Some("gone")), ("A", None), ("B", Some("left"))]);

	}

	#[test]
	fn a_position_used_twice_or_not_there_makes_no_change() {

		let mut F = file(&["A", "B"]);
		assert!(!reorder(&mut F, &[0, 0]));
		assert!(!reorder(&mut F, &[1, 5]));
		assert_eq!(names(&F), ["A", "B"]);

	}

	#[test]
	fn a_list_that_is_not_the_one_the_icon_was_picked_up_from_is_left_alone() {

		let mut F = file(&["A", "B", "C"]);
		assert!(!F.apply_order(&existing(&[2, 1, 0]), &strings(&["A", "C", "B"]), every));
		assert!(!F.apply_order(&existing(&[1, 0]), &strings(&["A", "B"]), every));
		assert_eq!(names(&F), ["A", "B", "C"]);

	}

	#[test]
	fn two_pins_that_start_one_program_can_be_reordered() {

		let Mk = |Name: &str, Args: &str| {
			let mut a = app("Chrome", true);
			a.name = Name.into();
			a.launch = Some(Launch::Exe { path: PathBuf::from(r"C:\apps\chrome.exe"), args: Args.into() });
			a
		};
		let (P, Q) = (Mk("Chrome Work", "--profile=w"), Mk("Chrome Home", "--profile=h"));
		let mut F = PinFile { version: 1, seeded: true, pins: vec![pin_from_app(&P).unwrap(), pin_from_app(&Q).unwrap(), pin_from_app(&app("Notes", true)).unwrap()], left: Vec::new() };
		assert!(reorder(&mut F, &[1, 0, 2]));
		assert_eq!(names(&F), ["Chrome Home", "Chrome Work", "Notes"]);
		assert!(reorder(&mut F, &[2, 0, 1]));
		assert_eq!(names(&F), ["Notes", "Chrome Home", "Chrome Work"]);
		assert!(matches!(&F.pins[1].launch, crate::dock::ownpins::LaunchRec::Exe { args: Args, .. } if Args == "--profile=h"));
		assert!(matches!(&F.pins[2].launch, crate::dock::ownpins::LaunchRec::Exe { args: Args, .. } if Args == "--profile=w"));

	}

	#[test]
	fn the_order_goes_through_the_pin_file_and_back() {

		use crate::dock::ownpins::{Changed, FILE, change, effective};
		let Dir = std::env::temp_dir().join(format!("fw-pinorder-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join(FILE);
		let Taskbar = || Some(["A", "B", "C"].iter().map(|N| pin_from_app(&app(N, true)).unwrap().to_pinned()).collect::<Vec<_>>());
		let Order = |path: &std::path::Path| match effective(path, |_| true) { crate::dock::ownpins::Effective::Own(V) => V, Other => panic!("{Other:?}") }.into_iter().map(|P| P.name).collect::<Vec<_>>();

		let First = existing(&[2, 0, 1]);
		assert_eq!(change(&path, Taskbar, |P| P, |f| f.apply_order(&First, &strings(&["A", "B", "C"]), every)), Ok(Changed::Written));
		assert_eq!(Order(&path), ["C", "A", "B"]);
		let Second = vec![Placed::Existing(0), Placed::Existing(1), Placed::New(Box::new(app("New", false))), Placed::Existing(2)];
		assert_eq!(change(&path, Taskbar, |P| P, |f| f.apply_order(&Second, &strings(&["C", "A", "B"]), every)), Ok(Changed::Written));
		assert_eq!(Order(&path), ["C", "A", "New", "B"]);
		let Before = std::fs::read(&path).unwrap();
		let Same = existing(&[0, 1, 2, 3]);
		assert_eq!(change(&path, Taskbar, |P| P, |f| f.apply_order(&Same, &strings(&["C", "A", "New", "B"]), every)), Ok(Changed::Same));
		assert_eq!(std::fs::read(&path).unwrap(), Before);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
