#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
	Open,
	RunAsAdmin,
	OpenLocation,
	Pin,
	Unpin,
	PinHere,
	PinEverywhere,
	PinStart,
	UnpinStart,
	Properties,
	MoveToMonitor(u32),
	FitToScreen,
	CloseWindow,
	CloseAll(usize),
	EndTask,
}

pub fn fixed_rows(CanStart: bool, OnDisk: bool, CanPin: bool, Pinned: bool, Windows: usize, CanEnd: bool) -> Vec<Fixed> {

	let mut Rows = Vec::new();
	if CanStart {
		Rows.push(Fixed::Open);
	}
	if CanStart && OnDisk {
		Rows.push(Fixed::RunAsAdmin);
	}
	if OnDisk {
		Rows.push(Fixed::OpenLocation);
	}
	if Pinned {
		Rows.push(Fixed::Unpin);
	} else if CanPin {
		Rows.push(Fixed::Pin);
	}
	if OnDisk {
		Rows.push(Fixed::Properties);
	}
	match Windows {
		0 => {}
		1 => Rows.push(Fixed::CloseWindow),
		n => Rows.push(Fixed::CloseAll(n)),
	}
	if Windows > 0 && CanEnd {
		Rows.push(Fixed::EndTask);
	}
	Rows

}

pub fn with_start_row(mut Rows: Vec<Fixed>, Start: Option<bool>) -> Vec<Fixed> {

	let Some(Pinned) = Start else { return Rows };
	let Row = if Pinned { Fixed::UnpinStart } else { Fixed::PinStart };
	let At = Rows.iter().position(|R| matches!(R, Fixed::Pin | Fixed::Unpin)).or_else(|| Rows.iter().position(|R| matches!(R, Fixed::Open)));
	Rows.insert(At.map_or(0, |I| I + 1), Row);
	Rows

}

pub fn with_screen_row(mut Rows: Vec<Fixed>, Here: Option<bool>) -> Vec<Fixed> {

	let Some(Here) = Here else { return Rows };
	let Row = if Here { Fixed::PinEverywhere } else { Fixed::PinHere };
	if let Some(At) = Rows.iter().position(|R| matches!(R, Fixed::Pin | Fixed::Unpin)) {
		let At = if Rows[At] == Fixed::Pin { At + 1 } else { At };
		Rows.insert(At, Row);
	}
	Rows

}

pub fn with_window_rows(mut Rows: Vec<Fixed>, Monitors: &[u32]) -> Vec<Fixed> {

	let OnMonitors = Monitors.iter().map(|n| Fixed::MoveToMonitor(*n));
	match Rows.iter().position(|R| matches!(R, Fixed::CloseWindow | Fixed::CloseAll(_))) {
		Some(At) => {
			Rows.splice(At..At, OnMonitors.chain(std::iter::once(Fixed::FitToScreen)));
		}
		None if Rows.contains(&Fixed::Open) => Rows.extend(OnMonitors),
		None => {}
	}
	Rows

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hideable {
	RunAsAdmin,
	OpenLocation,
	DockPin,
	StartPin,
	Properties,
	Monitor,
	Fit,
	Close,
	EndTask,
}

impl Hideable {
	pub const ALL: [Hideable; 9] = [
		Hideable::RunAsAdmin,
		Hideable::OpenLocation,
		Hideable::DockPin,
		Hideable::StartPin,
		Hideable::Properties,
		Hideable::Monitor,
		Hideable::Fit,
		Hideable::Close,
		Hideable::EndTask,
	];

	pub fn key(self) -> &'static str {
		match self {
			Hideable::RunAsAdmin => "admin",
			Hideable::OpenLocation => "location",
			Hideable::DockPin => "dock_pin",
			Hideable::StartPin => "start_pin",
			Hideable::Properties => "properties",
			Hideable::Monitor => "monitor",
			Hideable::Fit => "fit",
			Hideable::Close => "close",
			Hideable::EndTask => "end_task",
		}
	}

	pub fn of(Row: Fixed) -> Option<Hideable> {
		match Row {
			Fixed::Open => None,
			Fixed::RunAsAdmin => Some(Hideable::RunAsAdmin),
			Fixed::OpenLocation => Some(Hideable::OpenLocation),
			Fixed::Pin | Fixed::Unpin | Fixed::PinHere | Fixed::PinEverywhere => Some(Hideable::DockPin),
			Fixed::PinStart | Fixed::UnpinStart => Some(Hideable::StartPin),
			Fixed::Properties => Some(Hideable::Properties),
			Fixed::MoveToMonitor(_) => Some(Hideable::Monitor),
			Fixed::FitToScreen => Some(Hideable::Fit),
			Fixed::CloseWindow | Fixed::CloseAll(_) => Some(Hideable::Close),
			Fixed::EndTask => Some(Hideable::EndTask),
		}
	}
}

pub fn without_hidden(Rows: Vec<Fixed>, Hidden: &[String]) -> Vec<Fixed> {

	let IsHidden = |Row: Fixed| Hideable::of(Row).is_some_and(|H| Hidden.iter().any(|K| K == H.key()));
	let Shown: Vec<Fixed> = Rows.iter().copied().filter(|R| !IsHidden(*R)).collect();
	if Shown.is_empty() { Rows } else { Shown }

}

pub fn with_hidden(List: &[String], Row: Hideable, Hide: bool) -> Vec<String> {

	let Order = |K: &str| Hideable::ALL.iter().position(|H| H.key() == K).unwrap_or(usize::MAX);
	let mut Out: Vec<String> = List.iter().filter(|K| K.as_str() != Row.key()).cloned().collect();
	if Hide {
		Out.push(Row.key().to_string());
	}
	Out.sort_by_key(|K| Order(K));
	Out.dedup();
	Out

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowId {
	Entry(usize, usize),
	Fixed(Fixed),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
	pub titled: bool,
	pub entries: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
	Header(usize),
	Row(RowId),
	Separator,
}

pub const WIDTH: f32 = 272.0;
pub const ROW_H: f32 = 32.0;
pub const HEADER_H: f32 = 26.0;
pub const SEPARATOR_H: f32 = 9.0;
pub const PAD: f32 = 6.0;

pub const MAX_ENTRIES: usize = 10;

pub fn fit_entries(Sections: &[Shape], Fixed: &[Fixed], Room: f32) -> Vec<usize> {

	let mut Counts: Vec<usize> = Sections.iter().map(|S| S.entries.min(MAX_ENTRIES)).collect();
	let Height = |Counts: &[usize]| {
		let mut M = Menu::new(Fixed.to_vec());
		M.set_sections(Sections.iter().zip(Counts).map(|(S, &n)| Shape { titled: S.titled, entries: n }).collect());
		M.height()
	};
	while Height(&Counts) > Room {
		match Counts.iter().rposition(|&n| n > 0) {
			Some(I) => Counts[I] -= 1,
			None => break,
		}
	}
	Counts

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
	shapes: Vec<Shape>,
	fixed: Vec<Fixed>,
	hi: Option<RowId>,
}

impl Menu {
	pub fn new(Fixed: Vec<Fixed>) -> Menu {
		Menu { shapes: Vec::new(), fixed: Fixed, hi: None }
	}

	pub fn set_sections(&mut self, Shapes: Vec<Shape>) {

		self.shapes = Shapes.into_iter().filter(|S| S.entries > 0).collect();
		if matches!(self.hi, Some(RowId::Entry(..))) {
			self.hi = None;
		}

	}

	pub fn fixed(&self) -> &[Fixed] {
		&self.fixed
	}

	pub fn sections(&self) -> usize {
		self.shapes.len()
	}

	pub fn highlighted(&self) -> Option<RowId> {
		self.hi
	}

	pub fn rows(&self) -> Vec<RowId> {

		let mut Rows = Vec::new();
		for (S, Shape) in self.shapes.iter().enumerate() {
			Rows.extend((0..Shape.entries).map(|E| RowId::Entry(S, E)));
		}
		Rows.extend(self.fixed.iter().map(|F| RowId::Fixed(*F)));
		Rows

	}

	pub fn items(&self) -> Vec<Item> {

		let mut Items = Vec::new();
		for (S, Shape) in self.shapes.iter().enumerate() {
			if S > 0 {
				Items.push(Item::Separator);
			}
			if Shape.titled {
				Items.push(Item::Header(S));
			}
			Items.extend((0..Shape.entries).map(|E| Item::Row(RowId::Entry(S, E))));
		}
		if !self.shapes.is_empty() && !self.fixed.is_empty() {
			Items.push(Item::Separator);
		}
		Items.extend(self.fixed.iter().map(|F| Item::Row(RowId::Fixed(*F))));
		Items

	}

	pub fn height(&self) -> f32 {
		2.0 * PAD
			+ self
				.items()
				.iter()
				.map(|I| match I {
					Item::Header(_) => HEADER_H,
					Item::Row(_) => ROW_H,
					Item::Separator => SEPARATOR_H,
				})
				.sum::<f32>()
	}

	pub fn step(&mut self, Dir: i32) {

		let Rows = self.rows();
		if Rows.is_empty() {
			self.hi = None;
			return;
		}
		let n = Rows.len() as i32;
		let At = self.hi.and_then(|H| Rows.iter().position(|R| *R == H));
		let Next = match (At, Dir.signum()) {
			(None, D) if D < 0 => n - 1,
			(None, _) => 0,
			(Some(I), D) => (I as i32 + D).rem_euclid(n),
		};
		self.hi = Some(Rows[Next as usize]);

	}

	pub fn home(&mut self) {
		self.hi = self.rows().first().copied();
	}

	pub fn end(&mut self) {
		self.hi = self.rows().last().copied();
	}

	pub fn hover(&mut self, Row: Option<RowId>) {
		if Row.is_some() || self.hi.is_some() {
			self.hi = Row.filter(|R| self.rows().contains(R));
		}
	}
}

pub const MAX_DESCRIPTION_NAME: usize = 40;

pub fn menu_name(Pinned: bool, Current: &str, Display: Option<&str>, Description: Option<&str>) -> String {

	if Pinned && !Current.trim().is_empty() {
		return Current.to_string();
	}
	let Usable = |S: Option<&str>, Max: usize| S.map(str::trim).filter(|S| !S.is_empty() && S.chars().count() <= Max).map(str::to_string);
	Usable(Display, 80).or_else(|| Usable(Description, MAX_DESCRIPTION_NAME)).unwrap_or_else(|| Current.to_string())

}

pub fn better_name(Pinned: bool, Current: &str, Display: Option<&str>, Description: Option<&str>) -> Option<String> {

	let Name = menu_name(Pinned, Current, Display, Description);
	(Name != Current).then_some(Name)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_window_can_be_sent_to_another_monitor_and_fitted_from_the_menu() {

		let Two = with_window_rows(fixed_rows(true, false, true, true, 1, true), &[2]);
		assert_eq!(Two, vec![Fixed::Open, Fixed::Unpin, Fixed::MoveToMonitor(2), Fixed::FitToScreen, Fixed::CloseWindow, Fixed::EndTask]);
		let Three = with_window_rows(fixed_rows(true, false, true, false, 3, false), &[1, 3]);
		assert_eq!(Three, vec![Fixed::Open, Fixed::Pin, Fixed::MoveToMonitor(1), Fixed::MoveToMonitor(3), Fixed::FitToScreen, Fixed::CloseAll(3)]);
		assert_eq!(with_window_rows(fixed_rows(true, false, true, true, 1, false), &[]), vec![Fixed::Open, Fixed::Unpin, Fixed::FitToScreen, Fixed::CloseWindow]);
		assert_eq!(
			with_window_rows(fixed_rows(true, true, true, true, 0, false), &[1, 2]),
			vec![Fixed::Open, Fixed::RunAsAdmin, Fixed::OpenLocation, Fixed::Unpin, Fixed::Properties, Fixed::MoveToMonitor(1), Fixed::MoveToMonitor(2)]
		);
		assert_eq!(with_window_rows(fixed_rows(false, false, false, true, 0, false), &[1, 2]), vec![Fixed::Unpin]);

	}

	#[test]
	fn an_app_on_disk_can_be_started_as_administrator_shown_in_its_folder_and_asked_for_its_properties() {

		assert_eq!(
			fixed_rows(true, true, true, true, 1, true),
			vec![Fixed::Open, Fixed::RunAsAdmin, Fixed::OpenLocation, Fixed::Unpin, Fixed::Properties, Fixed::CloseWindow, Fixed::EndTask]
		);
		assert_eq!(fixed_rows(true, true, true, false, 0, false), vec![Fixed::Open, Fixed::RunAsAdmin, Fixed::OpenLocation, Fixed::Pin, Fixed::Properties]);
		assert!(!fixed_rows(true, false, true, true, 2, true).iter().any(|r| matches!(r, Fixed::RunAsAdmin | Fixed::OpenLocation | Fixed::Properties)));
		assert_eq!(fixed_rows(false, true, false, true, 0, false), vec![Fixed::OpenLocation, Fixed::Unpin, Fixed::Properties]);

	}

	#[test]
	fn end_task_is_the_last_row_of_a_running_app_that_can_be_ended() {

		assert_eq!(fixed_rows(true, false, true, false, 1, true), vec![Fixed::Open, Fixed::Pin, Fixed::CloseWindow, Fixed::EndTask]);
		assert_eq!(fixed_rows(true, false, true, true, 3, true), vec![Fixed::Open, Fixed::Unpin, Fixed::CloseAll(3), Fixed::EndTask]);
		assert_eq!(fixed_rows(true, false, true, true, 0, true), vec![Fixed::Open, Fixed::Unpin]);
		assert_eq!(fixed_rows(true, false, true, true, 2, false), vec![Fixed::Open, Fixed::Unpin, Fixed::CloseAll(2)]);
		let M = Menu::new(fixed_rows(true, false, true, false, 1, true));
		assert_eq!(M.rows().last(), Some(&RowId::Fixed(Fixed::EndTask)));

	}

	fn names(V: &[&str]) -> Vec<String> {
		V.iter().map(|S| S.to_string()).collect()
	}

	fn full(Windows: usize, Pinned: bool) -> Vec<Fixed> {
		with_window_rows(with_start_row(fixed_rows(true, true, true, Pinned, Windows, true), Some(Pinned)), &[1])
	}

	#[test]
	fn a_hidden_row_is_left_out_and_the_others_keep_their_order() {

		assert_eq!(without_hidden(full(1, true), &[]), full(1, true), "nothing hidden: the menu as it was");
		assert_eq!(
			without_hidden(full(1, true), &names(&["admin", "start_pin", "properties", "fit"])),
			vec![Fixed::Open, Fixed::OpenLocation, Fixed::Unpin, Fixed::MoveToMonitor(1), Fixed::CloseWindow, Fixed::EndTask]
		);
		assert_eq!(
			without_hidden(full(1, true), &names(&["close", "end_task"])),
			vec![Fixed::Open, Fixed::RunAsAdmin, Fixed::OpenLocation, Fixed::Unpin, Fixed::UnpinStart, Fixed::Properties, Fixed::MoveToMonitor(1), Fixed::FitToScreen]
		);
		assert_eq!(without_hidden(full(1, true), &names(&["gelecek"])), full(1, true), "a name of a later version hides nothing");

	}

	#[test]
	fn every_choice_hides_its_rows_in_both_their_forms_and_the_name_always_stays() {

		for H in Hideable::ALL {
			for Rows in [full(1, true), full(3, false)] {
				assert!(Rows.iter().any(|r| Hideable::of(*r) == Some(H)), "{H:?} is in the full menu");
				let Left = without_hidden(Rows.clone(), &names(&[H.key()]));
				assert_eq!(Left, Rows.into_iter().filter(|r| Hideable::of(*r) != Some(H)).collect::<Vec<_>>(), "{H:?}");
			}
		}
		let All: Vec<String> = Hideable::ALL.iter().map(|H| H.key().to_string()).collect();
		assert_eq!(without_hidden(full(1, true), &All), vec![Fixed::Open]);

	}

	#[test]
	fn a_menu_is_never_emptied() {

		assert_eq!(without_hidden(fixed_rows(false, false, false, false, 2, false), &names(&["close"])), vec![Fixed::CloseAll(2)]);
		assert!(without_hidden(Vec::new(), &names(&["close"])).is_empty());

	}

	#[test]
	fn the_hidden_rows_are_kept_once_and_in_the_menus_order() {

		assert_eq!(with_hidden(&[], Hideable::Fit, true), names(&["fit"]));
		assert_eq!(with_hidden(&names(&["fit"]), Hideable::RunAsAdmin, true), names(&["admin", "fit"]));
		assert_eq!(with_hidden(&names(&["admin", "fit"]), Hideable::Fit, true), names(&["admin", "fit"]), "hidden twice is hidden once");
		assert_eq!(with_hidden(&names(&["admin", "fit"]), Hideable::RunAsAdmin, false), names(&["fit"]));
		assert_eq!(with_hidden(&names(&["fit"]), Hideable::Close, false), names(&["fit"]), "shown again when it was not hidden: nothing");
		assert_eq!(with_hidden(&names(&["gelecek", "fit", "fit"]), Hideable::Close, true), names(&["fit", "close", "gelecek"]), "a name of a later version is kept");

	}

	#[test]
	fn a_running_app_with_one_window_gets_open_pin_and_close() {
		assert_eq!(fixed_rows(true, false, true, false, 1, false), vec![Fixed::Open, Fixed::Pin, Fixed::CloseWindow]);
	}

	#[test]
	fn a_pinned_app_offers_to_be_removed_and_several_windows_close_together() {
		assert_eq!(fixed_rows(true, false, true, true, 3, false), vec![Fixed::Open, Fixed::Unpin, Fixed::CloseAll(3)]);
	}

	#[test]
	fn an_app_that_is_not_running_has_no_close_row() {

		assert_eq!(fixed_rows(true, false, true, true, 0, false), vec![Fixed::Open, Fixed::Unpin]);
		assert_eq!(fixed_rows(true, false, true, false, 0, false), vec![Fixed::Open, Fixed::Pin]);

	}

	#[test]
	fn an_app_that_cannot_be_started_again_still_closes_and_a_pinned_one_can_always_be_unpinned() {

		assert_eq!(fixed_rows(false, false, false, false, 2, false), vec![Fixed::CloseAll(2)]);
		assert_eq!(fixed_rows(false, false, false, true, 0, false), vec![Fixed::Unpin]);
		assert!(fixed_rows(false, false, false, false, 0, false).is_empty());

	}

	fn shapes() -> Vec<Shape> {
		vec![Shape { titled: false, entries: 2 }, Shape { titled: true, entries: 1 }]
	}

	#[test]
	fn the_menu_before_the_sections_arrive_is_the_fixed_part_alone() {

		let M = Menu::new(fixed_rows(true, false, true, false, 1, false));
		assert_eq!(M.items(), vec![Item::Row(RowId::Fixed(Fixed::Open)), Item::Row(RowId::Fixed(Fixed::Pin)), Item::Row(RowId::Fixed(Fixed::CloseWindow))]);
		assert_eq!(M.height(), 2.0 * PAD + 3.0 * ROW_H);
		assert_eq!(M.sections(), 0);

	}

	#[test]
	fn sections_come_first_with_a_separator_between_them_and_before_the_fixed_part() {

		let mut M = Menu::new(vec![Fixed::Open, Fixed::Pin]);
		M.set_sections(shapes());
		assert_eq!(
			M.items(),
			vec![
				Item::Row(RowId::Entry(0, 0)),
				Item::Row(RowId::Entry(0, 1)),
				Item::Separator,
				Item::Header(1),
				Item::Row(RowId::Entry(1, 0)),
				Item::Separator,
				Item::Row(RowId::Fixed(Fixed::Open)),
				Item::Row(RowId::Fixed(Fixed::Pin)),
			]
		);
		assert_eq!(M.height(), 2.0 * PAD + 5.0 * ROW_H + HEADER_H + 2.0 * SEPARATOR_H);

	}

	#[test]
	fn empty_sections_are_dropped_and_no_separator_hangs_loose() {

		let mut M = Menu::new(vec![Fixed::Open]);
		M.set_sections(vec![Shape { titled: true, entries: 0 }, Shape { titled: false, entries: 0 }]);
		assert_eq!(M.sections(), 0);
		assert_eq!(M.items(), vec![Item::Row(RowId::Fixed(Fixed::Open))]);
		let mut M = Menu::new(vec![]);
		M.set_sections(vec![Shape { titled: false, entries: 1 }]);
		assert_eq!(M.items(), vec![Item::Row(RowId::Entry(0, 0))]);

	}

	#[test]
	fn a_long_section_is_cut_to_the_most_a_section_shows() {

		let Long = vec![Shape { titled: true, entries: 25 }, Shape { titled: true, entries: 3 }];
		assert_eq!(fit_entries(&Long, &[Fixed::Open, Fixed::Pin], 10_000.0), vec![MAX_ENTRIES, 3]);

	}

	#[test]
	fn when_the_room_is_short_lines_go_from_the_end_of_the_last_section_and_the_fixed_part_stays() {

		let Fixed = [Fixed::Open, Fixed::Pin, Fixed::CloseWindow];
		let Shapes = vec![Shape { titled: true, entries: 4 }, Shape { titled: true, entries: 10 }];
		let Counts = fit_entries(&Shapes, &Fixed, 400.0);
		let mut M = Menu::new(Fixed.to_vec());
		M.set_sections(Shapes.iter().zip(&Counts).map(|(S, &n)| Shape { titled: S.titled, entries: n }).collect());
		assert!(M.height() <= 400.0, "the menu fits: {}", M.height());
		assert_eq!(Counts[0], 4, "the first section keeps all its lines while the last one can give");
		assert!(Counts[1] < 10);
		let mut More = Counts.clone();
		More[1] += 1;
		let mut M2 = Menu::new(Fixed.to_vec());
		M2.set_sections(Shapes.iter().zip(&More).map(|(S, &n)| Shape { titled: S.titled, entries: n }).collect());
		assert!(M2.height() > 400.0);
		assert!(Fixed.iter().all(|f| M.rows().contains(&RowId::Fixed(*f))));
		assert_eq!(M.rows().len(), Counts.iter().sum::<usize>() + Fixed.len());

	}

	#[test]
	fn a_room_that_holds_only_the_fixed_part_drops_every_line() {

		let Fixed = [Fixed::Open, Fixed::Pin];
		let Counts = fit_entries(&[Shape { titled: false, entries: 5 }, Shape { titled: true, entries: 5 }], &Fixed, 2.0 * PAD + 2.0 * ROW_H);
		assert_eq!(Counts, vec![0, 0]);
		assert_eq!(fit_entries(&[Shape { titled: false, entries: 5 }], &Fixed, 1.0), vec![0]);

	}

	#[test]
	fn the_arrows_walk_the_rows_top_to_bottom_and_wrap() {

		let mut M = Menu::new(vec![Fixed::Open, Fixed::Pin]);
		M.set_sections(vec![Shape { titled: false, entries: 1 }]);
		assert_eq!(M.highlighted(), None);
		M.step(1);
		assert_eq!(M.highlighted(), Some(RowId::Entry(0, 0)));
		M.step(1);
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Open)));
		M.step(1);
		M.step(1);
		assert_eq!(M.highlighted(), Some(RowId::Entry(0, 0)), "wrapped from the last to the first");
		M.step(-1);
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Pin)), "and back");

	}

	#[test]
	fn up_from_nothing_chooses_the_last_row_and_home_and_end_go_to_the_ends() {

		let mut M = Menu::new(vec![Fixed::Open, Fixed::Pin, Fixed::CloseWindow]);
		M.step(-1);
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::CloseWindow)));
		M.home();
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Open)));
		M.end();
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::CloseWindow)));

	}

	#[test]
	fn the_sections_arriving_keep_a_highlighted_fixed_row() {

		let mut M = Menu::new(vec![Fixed::Open, Fixed::Pin]);
		M.step(1);
		M.step(1);
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Pin)));
		M.set_sections(shapes());
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Pin)), "the row the user moved to is still the one");
		M.step(-1);
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Open)));
		M.step(-1);
		assert_eq!(M.highlighted(), Some(RowId::Entry(1, 0)), "up from the first fixed row reaches the last entry");

	}

	#[test]
	fn the_name_line_is_the_display_name_then_the_description_then_the_file_name() {

		assert_eq!(menu_name(false, "WindowsTerminal", Some("Terminal"), None), "Terminal");
		assert_eq!(menu_name(false, "WindowsTerminal", Some("Terminal"), Some("Windows Terminal")), "Terminal", "the Start panel's name wins");
		assert_eq!(menu_name(false, "Code", None, Some("Visual Studio Code")), "Visual Studio Code");
		assert_eq!(menu_name(false, "Code", None, None), "Code");
		assert_eq!(menu_name(false, "Code", Some("  "), Some("")), "Code", "blank answers are no answers");

	}

	#[test]
	fn a_better_name_is_one_that_differs() {

		assert_eq!(better_name(false, "WindowsTerminal", Some("Terminal"), None).as_deref(), Some("Terminal"));
		assert_eq!(better_name(false, "Terminal", Some("Terminal"), None), None);
		assert_eq!(better_name(false, "Code", None, None), None);
		assert_eq!(better_name(true, "Chrome", Some("Google Chrome"), None), None);

	}

	#[test]
	fn a_pinned_app_keeps_the_name_the_dock_shows_for_it() {

		assert_eq!(menu_name(true, "Chrome", Some("Google Chrome"), Some("Google Chrome")), "Chrome");
		assert_eq!(menu_name(true, " ", Some("Google Chrome"), None), "Google Chrome");

	}

	#[test]
	fn a_description_that_is_a_sentence_is_not_a_name_but_a_display_name_may_be_longer() {

		let Sentence = "Microsoft (R) Windows Based Script Host for the console";
		assert!(Sentence.chars().count() > MAX_DESCRIPTION_NAME);
		assert_eq!(menu_name(false, "Cscript", None, Some(Sentence)), "Cscript");
		let AtLimit = "x".repeat(MAX_DESCRIPTION_NAME);
		assert_eq!(menu_name(false, "A", None, Some(&AtLimit)), AtLimit);
		assert_eq!(menu_name(false, "A", Some("Microsoft Edge Beta Preview Channel Browser"), None), "Microsoft Edge Beta Preview Channel Browser");
		assert_eq!(menu_name(false, "A", Some("  Paint "), None), "Paint");

	}

	#[test]
	fn a_menu_with_no_rows_has_nothing_to_highlight() {

		let mut M = Menu::new(vec![]);
		M.step(1);
		M.home();
		M.end();
		assert_eq!(M.highlighted(), None);
		assert_eq!(M.height(), 2.0 * PAD);

	}

	#[test]
	fn the_pointer_highlights_the_row_under_it_and_none_when_it_leaves() {

		let mut M = Menu::new(vec![Fixed::Open, Fixed::Pin]);
		M.hover(Some(RowId::Fixed(Fixed::Pin)));
		assert_eq!(M.highlighted(), Some(RowId::Fixed(Fixed::Pin)));
		M.hover(None);
		assert_eq!(M.highlighted(), None);
		M.hover(Some(RowId::Entry(5, 5)));
		assert_eq!(M.highlighted(), None);

	}

	#[test]
	fn starts_pin_row_goes_under_the_docks_own() {

		assert_eq!(with_start_row(vec![Fixed::Open, Fixed::Pin, Fixed::CloseWindow], Some(false)), vec![Fixed::Open, Fixed::Pin, Fixed::PinStart, Fixed::CloseWindow]);
		assert_eq!(with_start_row(vec![Fixed::Open, Fixed::Unpin], Some(true)), vec![Fixed::Open, Fixed::Unpin, Fixed::UnpinStart]);
		assert_eq!(with_start_row(vec![Fixed::Open, Fixed::CloseWindow], Some(false)), vec![Fixed::Open, Fixed::PinStart, Fixed::CloseWindow]);
		assert_eq!(with_start_row(vec![Fixed::Open, Fixed::Pin], None), vec![Fixed::Open, Fixed::Pin], "not offered");

	}

	#[test]
	fn the_screen_row_stands_with_the_docks_own_pin_row() {

		assert_eq!(with_screen_row(vec![Fixed::Open, Fixed::Pin, Fixed::PinStart, Fixed::CloseWindow], Some(false)), vec![Fixed::Open, Fixed::Pin, Fixed::PinHere, Fixed::PinStart, Fixed::CloseWindow]);
		assert_eq!(with_screen_row(vec![Fixed::Open, Fixed::Unpin, Fixed::UnpinStart], Some(false)), vec![Fixed::Open, Fixed::PinHere, Fixed::Unpin, Fixed::UnpinStart]);
		assert_eq!(with_screen_row(vec![Fixed::Open, Fixed::Unpin], Some(true)), vec![Fixed::Open, Fixed::PinEverywhere, Fixed::Unpin]);
		assert_eq!(with_screen_row(vec![Fixed::Open, Fixed::Pin], None), vec![Fixed::Open, Fixed::Pin]);
		assert_eq!(with_screen_row(vec![Fixed::CloseAll(2)], Some(false)), vec![Fixed::CloseAll(2)]);
		let Hidden = ["dock_pin".to_string()];
		assert_eq!(without_hidden(with_screen_row(vec![Fixed::Open, Fixed::Pin], Some(false)), &Hidden), vec![Fixed::Open]);
		assert_eq!(without_hidden(with_screen_row(vec![Fixed::Open, Fixed::Unpin], Some(true)), &Hidden), vec![Fixed::Open]);

	}
}
