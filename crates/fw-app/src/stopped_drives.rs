use gpui::{App, AppContext, BorrowAppContext, Global};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedDrive {
	pub letter: char,
	pub label: String,
	pub device_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoppedDrives {
	pub drives: Vec<StoppedDrive>,
	pub busy: Option<char>,
}

impl StoppedDrives {
	fn add_drive(&mut self, Drive: StoppedDrive) {
		if let Some(Existing) = self.drives.iter_mut().find(|D| D.letter == Drive.letter) {
			*Existing = Drive;
		} else {
			self.drives.push(Drive);
		}
	}

	fn remove_letter(&mut self, Letter: char) -> Option<StoppedDrive> {

		let Letter = Letter.to_ascii_uppercase();
		let Ix = self.drives.iter().position(|D| D.letter == Letter)?;
		let Removed = self.drives.remove(Ix);
		if self.busy == Some(Letter) {
			self.busy = None;
		}
		Some(Removed)

	}

	fn retain_present_letters(&mut self, Active: &[char]) {

		let Before = self.drives.len();
		self.drives.retain(|D| !Active.contains(&D.letter));
		if self.drives.len() != Before && self.busy.is_some_and(|L| !self.drives.iter().any(|D| D.letter == L)) {
			self.busy = None;
		}

	}

	fn set_busy_letter(&mut self, Busy: Option<char>) {
		self.busy = Busy.map(|L| L.to_ascii_uppercase());
	}

	fn is_stopped_letter(&self, Letter: char) -> bool {

		let Letter = Letter.to_ascii_uppercase();
		self.drives.iter().any(|D| D.letter == Letter)

	}
}

impl Global for StoppedDrives {}

fn ensure(Cx: &mut App) {
	if !Cx.has_global::<StoppedDrives>() {
		Cx.set_global(StoppedDrives::default());
	}
}

pub fn list(Cx: &App) -> Vec<StoppedDrive> {
	Cx.try_global::<StoppedDrives>().map(|S| S.drives.clone()).unwrap_or_default()
}

pub fn add(Drive: StoppedDrive, Cx: &mut App) {

	ensure(Cx);
	let mut Drive = Drive;
	Drive.letter = Drive.letter.to_ascii_uppercase();
	Cx.update_global::<StoppedDrives, _>(|S, _| S.add_drive(Drive));
	Cx.refresh_windows();

}

pub fn remove(Letter: char, Cx: &mut App) {

	if !Cx.has_global::<StoppedDrives>() {
		return;
	}
	Cx.update_global::<StoppedDrives, _>(|S, _| {
		S.remove_letter(Letter);
	});
	Cx.refresh_windows();

}

pub fn busy(Cx: &App) -> Option<char> {
	Cx.try_global::<StoppedDrives>().and_then(|S| S.busy)
}

pub fn set_busy(Letter: Option<char>, Cx: &mut App) {

	ensure(Cx);
	Cx.update_global::<StoppedDrives, _>(|S, _| S.set_busy_letter(Letter));
	Cx.refresh_windows();

}

pub fn retain_present(Active: &[fw_win::drives::Drive], Cx: &mut App) {

	if !Cx.has_global::<StoppedDrives>() {
		return;
	}
	let Letters: Vec<char> = Active.iter().map(|D| D.letter.to_ascii_uppercase()).collect();
	let Changed = Cx.read_global::<StoppedDrives, _>(|S, _| S.drives.iter().any(|D| Letters.contains(&D.letter)));
	if Changed {
		Cx.update_global::<StoppedDrives, _>(|S, _| S.retain_present_letters(&Letters));
		Cx.refresh_windows();
	}

}

pub fn is_stopped(Letter: char, Cx: &App) -> bool {
	Cx.try_global::<StoppedDrives>().is_some_and(|S| S.is_stopped_letter(Letter))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn drive(Letter: char, Label: &str) -> StoppedDrive {
		StoppedDrive { letter: Letter, label: Label.to_string(), device_id: format!("USB\\VID_1\\{Letter}") }
	}

	#[test]
	fn adding_a_letter_twice_replaces_it_and_keeps_the_order() {

		let mut S = StoppedDrives::default();
		S.add_drive(drive('E', "ONE"));
		S.add_drive(drive('F', "TWO"));
		S.add_drive(StoppedDrive { letter: 'E', label: "NEW".into(), device_id: "USB\\VID_2\\E".into() });
		assert_eq!(S.drives, vec![StoppedDrive { letter: 'E', label: "NEW".into(), device_id: "USB\\VID_2\\E".into() }, drive('F', "TWO")]);
		assert!(S.is_stopped_letter('E'));
		assert!(!S.is_stopped_letter('G'));

	}

	#[test]
	fn an_active_drive_clears_its_stopped_entry_and_busy_state() {

		let mut S = StoppedDrives::default();
		S.add_drive(drive('E', "ONE"));
		S.add_drive(drive('F', "TWO"));
		S.set_busy_letter(Some('E'));
		assert_eq!(S.busy, Some('E'));
		S.retain_present_letters(&['C']);
		assert_eq!(S.drives.len(), 2);
		assert_eq!(S.busy, Some('E'));
		S.retain_present_letters(&['C', 'E']);
		assert_eq!(S.drives, vec![drive('F', "TWO")]);
		assert_eq!(S.busy, None);

	}

	#[test]
	fn removing_a_drive_clears_busy_only_for_that_letter() {

		let mut S = StoppedDrives::default();
		S.add_drive(drive('E', "ONE"));
		S.add_drive(drive('F', "TWO"));
		S.set_busy_letter(Some('E'));
		assert!(S.remove_letter('G').is_none());
		assert_eq!(S.busy, Some('E'));
		assert_eq!(S.remove_letter('E'), Some(drive('E', "ONE")));
		assert_eq!(S.busy, None);
		S.set_busy_letter(Some('F'));
		assert_eq!(S.remove_letter('F'), Some(drive('F', "TWO")));
		assert!(S.drives.is_empty());
		assert_eq!(S.busy, None);

	}

	#[test]
	fn busy_can_be_set_and_cleared() {

		let mut S = StoppedDrives::default();
		S.set_busy_letter(Some('z'));
		assert_eq!(S.busy, Some('Z'));
		S.set_busy_letter(None);
		assert_eq!(S.busy, None);

	}
}
