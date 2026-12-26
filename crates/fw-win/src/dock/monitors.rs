use super::layout::{MARGIN_SIDE, MIN_GAP, Rect};
use super::system::MonitorInfo;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
	pub name: String,
	pub info: MonitorInfo,
	pub primary: bool,
}

pub fn displays() -> Vec<Display> {

	use windows::Win32::Foundation::{LPARAM, RECT};
	use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
	use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
	use windows::core::BOOL;

	unsafe extern "system" fn each(Hmon: HMONITOR, _dc: HDC, _r: *mut RECT, Lparam: LPARAM) -> BOOL {

		unsafe {
			let List = &mut *(Lparam.0 as *mut Vec<Display>);
			let mut Mi = MONITORINFOEXW::default();
			Mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
			if GetMonitorInfoW(Hmon, &mut Mi.monitorInfo as *mut _ as *mut _).as_bool() {
				let Name = String::from_utf16_lossy(&Mi.szDevice).trim_end_matches('\0').to_string();
				let (r, W) = (Mi.monitorInfo.rcMonitor, Mi.monitorInfo.rcWork);
				let (mut Dx, mut Dy) = (0u32, 0u32);
				let Dpi = if GetDpiForMonitor(Hmon, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy).is_ok() && Dx > 0 { Dx } else { 96 };
				List.push(Display {
					name: Name,
					info: MonitorInfo { handle: Hmon.0 as isize, rect: Rect::new(r.left, r.top, r.right, r.bottom), work: Rect::new(W.left, W.top, W.right, W.bottom), dpi: Dpi },
					primary: Mi.monitorInfo.dwFlags & 1 != 0,
				});
			}
		}
		BOOL(1)

	}
	let mut V: Vec<Display> = Vec::new();
	let _aware = super::system::aware_thread();
	unsafe {
		let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut V as *mut Vec<Display> as isize));
	}
	order(&mut V);
	V

}

pub fn monitor_of_window(Hwnd: isize) -> Option<isize> {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MonitorFromRect, MonitorFromWindow};
	use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsIconic, IsWindow, WINDOWPLACEMENT};
	let H = HWND(Hwnd as *mut _);
	let _aware = super::system::aware_thread();
	unsafe {
		if !IsWindow(Some(H)).as_bool() {
			return None;
		}
		let Mon = if IsIconic(H).as_bool() {
			let mut Wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
			GetWindowPlacement(H, &mut Wp).ok()?;
			MonitorFromRect(&Wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST)
		} else {
			MonitorFromWindow(H, MONITOR_DEFAULTTONULL)
		};
		(!Mon.is_invalid()).then_some(Mon.0 as isize)
	}

}

pub fn order(List: &mut [Display]) {
	List.sort_by(|a, B| B.primary.cmp(&a.primary).then(a.info.rect.left.cmp(&B.info.rect.left)).then(a.info.rect.top.cmp(&B.info.rect.top)).then(a.name.cmp(&B.name)));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
	Close(String),
	Refresh(String),
	Open(String),
}

pub fn usable(Displays: &[Display]) -> bool {
	Displays.iter().any(|D| D.primary)
}

pub fn watch_ticks(SwitchOn: bool, HaveSecondary: bool, Displays: &[Display]) -> bool {
	HaveSecondary || (SwitchOn && Displays.len() > 1)
}

pub fn wanted(SwitchOn: bool, Displays: &[Display]) -> Vec<&Display> {

	if !SwitchOn {
		return Vec::new();
	}
	Displays.iter().filter(|D| !D.primary).collect()

}

pub fn reopen_delay_ms(Attempt: u32) -> Option<u64> {

	const DELAYS: [u64; 6] = [1_000, 2_000, 4_000, 8_000, 15_000, 30_000];
	DELAYS.get(Attempt as usize).copied()

}

pub fn reconcile(Current: &[(String, MonitorInfo)], Displays: &[Display], SwitchOn: bool) -> Vec<Change> {

	if SwitchOn && !usable(Displays) {
		return Vec::new();
	}
	let Want = wanted(SwitchOn, Displays);
	let mut Out: Vec<Change> = Current.iter().filter(|(N, _)| !Want.iter().any(|D| &D.name == N)).map(|(N, _)| Change::Close(N.clone())).collect();
	for (Name, Seen) in Current {
		if let Some(D) = Want.iter().find(|D| &D.name == Name)
			&& D.info != *Seen
		{
			Out.push(Change::Refresh(Name.clone()));
		}
	}
	Out.extend(Want.iter().filter(|D| !Current.iter().any(|(N, _)| N == &D.name)).map(|D| Change::Open(D.name.clone())));
	Out

}

pub const TOLD_KEPT: usize = 3;

pub fn remember_band(Told: &mut Vec<i32>, Band: i32) {

	Told.retain(|t| *t != Band);
	Told.insert(0, Band);
	Told.truncate(TOLD_KEPT);

}

pub fn placement_area(rect: Rect, Work: Rect, Told: &[i32]) -> Rect {

	let Below = rect.bottom - Work.bottom;
	let Sides = Work.left == rect.left && Work.right == rect.right && Work.top == rect.top;
	if Sides && Below > 0 && Told.iter().any(|t| (*t - Below).abs() <= 1) { Rect::new(Work.left, Work.top, Work.right, rect.bottom) } else { Work }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
	Field,
	Button,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wants {
	pub area: f32,
	pub left_field: f32,
	pub left_button: f32,
	pub right_with_bell: f32,
	pub middle: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Content {
	pub primary: bool,
	pub search: Search,
	pub bell: bool,
}

impl Content {
	pub fn weather(&self) -> bool {
		self.primary
	}

	pub fn system_controls(&self) -> bool {
		self.primary
	}

	pub const HOME: Content = Content { primary: true, search: Search::Field, bell: true };
}

pub fn content(Primary: bool, W: &Wants) -> Content {

	if Primary {
		return Content::HOME;
	}
	let Others = 2.0 * MARGIN_SIDE + 2.0 * MIN_GAP;
	let NeedMiddle = W.middle;
	let Fits = |Left: f32, Right: f32| W.area - Others - Left - Right >= NeedMiddle;
	if Fits(W.left_field, W.right_with_bell) {
		return Content { primary: false, search: Search::Field, bell: true };
	}
	if Fits(W.left_button, W.right_with_bell) {
		return Content { primary: false, search: Search::Button, bell: true };
	}
	Content { primary: false, search: Search::Button, bell: false }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppsWhere {
	#[default]
	Everywhere,
	WindowMonitor,
}

pub fn rule_for(Docks: usize, Setting: AppsWhere, MonitorHandle: isize) -> (AppsWhere, isize) {
	if Docks <= 1 { (AppsWhere::Everywhere, 0) } else { (Setting, MonitorHandle) }
}

pub fn new_ids<K: PartialEq + Clone>(Have: &[K], Want: &[K]) -> Vec<K> {
	Want.iter().filter(|K| !Have.contains(K)).cloned().collect()
}

pub fn keep_window(Mode: AppsWhere, WindowMonitor: Option<isize>, This: isize) -> bool {
	match Mode {
		AppsWhere::Everywhere => true,
		AppsWhere::WindowMonitor => WindowMonitor.is_none_or(|M| M == This),
	}
}

pub fn filter_groups<T>(Mode: AppsWhere, This: isize, Groups: Vec<(String, Vec<T>)>, MonitorOf: impl Fn(&T) -> Option<isize>) -> Vec<(String, Vec<T>)> {

	if Mode == AppsWhere::Everywhere {
		return Groups;
	}
	Groups
		.into_iter()
		.filter_map(|(Key, Windows)| {
			let Kept: Vec<T> = Windows.into_iter().filter(|W| keep_window(Mode, MonitorOf(W), This)).collect();
			(!Kept.is_empty()).then_some((Key, Kept))
		})
		.collect()

}

pub fn panel_target<K: Clone + PartialEq>(Pressed: Option<&K>, Pointer: Option<(i32, i32)>, Rects: &[(K, Rect)], Home: &K) -> K {

	if let Some(K) = Pressed
		&& Rects.iter().any(|(R, _)| R == K)
	{
		return K.clone();
	}
	if let Some((X, Y)) = Pointer
		&& let Some((K, _)) = Rects.iter().find(|(_, R)| R.contains(X, Y))
	{
		return K.clone();
	}
	Home.clone()

}

pub fn key_target<K>(StartOpenOn: Option<K>, Pointer: K) -> K {
	StartOpenOn.unwrap_or(Pointer)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelAction {
	Open,
	Close,
	MoveTo,
}

pub fn panel_request<P: PartialEq, K: PartialEq>(open: Option<(&P, &K)>, Want: (&P, &K)) -> PanelAction {
	match open {
		Some((p, K)) if p == Want.0 && K == Want.1 => PanelAction::Close,
		Some((p, _)) if p == Want.0 => PanelAction::MoveTo,
		_ => PanelAction::Open,
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_window_that_could_not_be_opened_is_tried_again_a_few_times_at_growing_waits_then_left() {

		let Waits: Vec<u64> = (0..).map_while(super::reopen_delay_ms).collect();
		assert_eq!(Waits.len(), 6);
		assert!(Waits.windows(2).all(|w| w[0] < w[1]), "{Waits:?}");
		assert!(Waits.iter().sum::<u64>() >= 30_000);
		assert_eq!(super::reopen_delay_ms(6), None);

	}

	use super::*;

	fn info(Handle: isize, rect: Rect, Dpi: u32) -> MonitorInfo {
		MonitorInfo { handle: Handle, rect, work: rect, dpi: Dpi }
	}

	fn primary() -> Display {
		Display { name: r"\\.\DISPLAY1".into(), info: info(1, Rect::new(0, 0, 2560, 1440), 96), primary: true }
	}

	fn portrait() -> Display {
		Display { name: r"\\.\DISPLAY2".into(), info: info(2, Rect::new(2560, -618, 4000, 1942), 96), primary: false }
	}

	fn third() -> Display {
		Display { name: r"\\.\DISPLAY3".into(), info: info(3, Rect::new(-1920, 0, 0, 1080), 144), primary: false }
	}

	#[test]
	fn one_monitor_or_the_switch_off_has_no_secondary_dock() {

		assert!(wanted(true, &[primary()]).is_empty(), "one monitor: today's single dock");
		assert!(wanted(false, &[primary(), portrait(), third()]).is_empty(), "the switch off: today's single dock");
		assert_eq!(reconcile(&[], &[primary()], true), vec![]);
		assert_eq!(reconcile(&[], &[primary(), portrait()], false), vec![]);

	}

	#[test]
	fn every_other_monitor_gets_a_dock_and_the_primary_one_does_not_get_a_second() {

		let All = [primary(), portrait(), third()];
		let Names: Vec<&str> = wanted(true, &All).iter().map(|D| D.name.as_str()).collect();
		assert_eq!(Names, [r"\\.\DISPLAY2", r"\\.\DISPLAY3"]);
		assert_eq!(reconcile(&[], &All, true), vec![Change::Open(r"\\.\DISPLAY2".into()), Change::Open(r"\\.\DISPLAY3".into())]);

	}

	#[test]
	fn a_monitor_that_is_added_gets_a_dock_and_one_that_is_removed_loses_it() {

		let Have = vec![(portrait().name, portrait().info)];
		let Now = [primary(), portrait(), third()];
		assert_eq!(reconcile(&Have, &Now, true), vec![Change::Open(r"\\.\DISPLAY3".into())]);
		assert_eq!(reconcile(&Have, &[primary()], true), vec![Change::Close(r"\\.\DISPLAY2".into())]);
		let Swapped = [primary(), third()];
		assert_eq!(reconcile(&Have, &Swapped, true), vec![Change::Close(r"\\.\DISPLAY2".into()), Change::Open(r"\\.\DISPLAY3".into())]);

	}

	#[test]
	fn the_switch_going_off_closes_every_secondary_dock() {

		let Have = vec![(portrait().name, portrait().info), (third().name, third().info)];
		assert_eq!(reconcile(&Have, &[primary(), portrait(), third()], false), vec![Change::Close(r"\\.\DISPLAY2".into()), Change::Close(r"\\.\DISPLAY3".into())]);

	}

	#[test]
	fn a_dock_is_known_by_the_monitors_name_and_not_by_its_handle() {

		let Have = vec![(portrait().name, portrait().info)];
		let mut Moved = portrait();
		Moved.info = info(77, Rect::new(2560, 0, 4000, 2560), 96);
		assert_eq!(reconcile(&Have, &[primary(), Moved], true), vec![Change::Refresh(r"\\.\DISPLAY2".into())]);
		assert_eq!(reconcile(&Have, &[primary(), portrait()], true), vec![]);
		let mut Scaled = portrait();
		Scaled.info.dpi = 144;
		assert_eq!(reconcile(&Have, &[primary(), Scaled], true), vec![Change::Refresh(r"\\.\DISPLAY2".into())]);

	}

	#[test]
	fn when_the_primary_monitor_changes_the_new_primary_loses_its_secondary_dock_and_the_old_one_gets_one() {

		let Have = vec![(portrait().name, portrait().info)];
		let mut P2 = portrait();
		P2.primary = true;
		let mut P1 = primary();
		P1.primary = false;
		let mut Now = [P1, P2];
		order(&mut Now);
		assert!(Now[0].primary, "the primary one is first");
		assert_eq!(reconcile(&Have, &Now, true), vec![Change::Close(r"\\.\DISPLAY2".into()), Change::Open(r"\\.\DISPLAY1".into())]);

	}

	#[test]
	fn the_docks_are_ordered_by_where_the_monitors_are_and_not_by_the_order_windows_lists_them() {

		let mut V = vec![third(), portrait(), primary()];
		order(&mut V);
		assert_eq!(V.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), [r"\\.\DISPLAY1", r"\\.\DISPLAY3", r"\\.\DISPLAY2"]);

	}

	#[test]
	fn this_pcs_monitors_are_listed_when_there_is_a_display() {

		let List = displays();
		assert!(!List.is_empty());
		assert_eq!(List.iter().filter(|D| D.primary).count(), 1, "exactly one primary monitor");
		assert!(List[0].primary);
		assert!(List.iter().all(|D| !D.name.is_empty() && D.info.rect.width() > 0 && D.info.scale() > 0.5));
		let Names: std::collections::HashSet<_> = List.iter().map(|D| &D.name).collect();
		assert_eq!(Names.len(), List.len(), "device names are unique");

	}

	fn wants(Area: f32) -> Wants {
		Wants { area: Area, left_field: 276.0, left_button: 88.0, right_with_bell: 150.0, middle: 560.0 }
	}

	#[test]
	fn the_primary_docks_content_is_everything_at_every_width() {

		for Area in [200.0, 800.0, 1366.0, 2560.0] {
			assert_eq!(content(true, &wants(Area)), Content::HOME, "{Area}");
		}
		assert!(Content::HOME.weather() && Content::HOME.system_controls());

	}

	#[test]
	fn a_secondary_dock_never_has_the_weather_the_tray_the_network_or_the_volume() {
		for Area in [400.0, 1440.0, 2560.0] {
			let C = content(false, &wants(Area));
			assert!(!C.weather() && !C.system_controls(), "{Area}");
		}
	}

	#[test]
	fn a_wide_enough_secondary_monitor_keeps_the_field_and_the_bell() {
		assert_eq!(content(false, &wants(1440.0)), Content { primary: false, search: Search::Field, bell: true });
	}

	#[test]
	fn on_a_narrow_monitor_the_search_field_gives_way_first_then_the_bell() {

		let Others = 2.0 * MARGIN_SIDE + 2.0 * MIN_GAP;
		let W = wants(0.0);
		let Full = Others + W.left_field + W.right_with_bell + W.middle;
		assert_eq!(content(false, &wants(Full)).search, Search::Field);
		assert_eq!(content(false, &wants(Full - 1.0)), Content { primary: false, search: Search::Button, bell: true }, "one unit short: the field becomes a button");
		let Buttoned = Others + W.left_button + W.right_with_bell + W.middle;
		assert_eq!(content(false, &wants(Buttoned)), Content { primary: false, search: Search::Button, bell: true });
		assert_eq!(content(false, &wants(Buttoned - 1.0)), Content { primary: false, search: Search::Button, bell: false }, "one more unit short: the bell goes");
		assert_eq!(content(false, &wants(100.0)), Content { primary: false, search: Search::Button, bell: false });

	}

	#[test]
	fn the_middle_island_is_not_asked_to_squeeze_while_the_field_or_the_bell_can_still_give_room() {

		let mut W = wants(1440.0);
		W.middle = 1620.0;
		assert_eq!(content(false, &W), Content { primary: false, search: Search::Button, bell: false });
		W.middle = 1440.0 - (2.0 * MARGIN_SIDE + 2.0 * MIN_GAP) - W.left_button - W.right_with_bell;
		assert_eq!(content(false, &W), Content { primary: false, search: Search::Button, bell: true });
		W.middle = 190.0;
		assert_eq!(content(false, &W), Content { primary: false, search: Search::Field, bell: true });

	}

	#[test]
	fn the_islands_of_a_secondary_dock_stand_on_the_monitors_bottom_inside_the_band_it_reserved() {

		let rect = Rect::new(-1440, -200, 0, 2359);
		let Work = Rect::new(-1440, -200, 0, 2279);
		assert_eq!(placement_area(rect, Work, &[80]), rect);
		assert_eq!(placement_area(rect, Work, &[56, 80]), rect);
		assert_eq!(placement_area(rect, Rect::new(-1440, -200, 0, 2303), &[56, 80]), rect, "the thin band (56 px) too");
		assert_eq!(placement_area(rect, Work, &[]), Work);
		assert_eq!(placement_area(rect, Rect::new(-1440, -200, 0, 2311), &[80, 56]), Rect::new(-1440, -200, 0, 2311));
		assert_eq!(placement_area(rect, Rect::new(-1400, -200, 0, 2279), &[80]), Rect::new(-1400, -200, 0, 2279));
		assert_eq!(placement_area(rect, rect, &[80]), rect);

	}

	#[test]
	fn only_the_last_bands_told_are_remembered_and_each_once() {

		let mut Told = Vec::new();
		for Band in [80, 56, 80, 56, 80, 44, 92] {
			remember_band(&mut Told, Band);
		}
		assert_eq!(Told, [92, 44, 80]);
		remember_band(&mut Told, 44);
		assert_eq!(Told, [44, 92, 80]);

	}

	#[test]
	fn a_list_that_failed_to_read_changes_nothing() {

		let Have = vec![(portrait().name, portrait().info)];
		assert!(!usable(&[]));
		assert_eq!(reconcile(&Have, &[], true), vec![], "an empty list does not close the docks");
		assert_eq!(reconcile(&Have, &[portrait()], true), vec![], "a list with no primary monitor does not either");
		assert_eq!(reconcile(&Have, &[], false), vec![Change::Close(portrait().name)]);
		assert!(usable(&[primary()]));

	}

	#[test]
	fn the_two_second_look_runs_only_when_there_is_a_second_monitor_to_look_at() {

		assert!(!watch_ticks(true, false, &[primary()]));
		assert!(!watch_ticks(false, false, &[primary(), portrait()]));
		assert!(watch_ticks(true, false, &[primary(), portrait()]));
		assert!(watch_ticks(true, true, &[primary()]));
		assert!(watch_ticks(false, true, &[]));

	}

	#[test]
	fn a_series_of_plug_events_walks_the_list_of_docks_by_name() {

		let mut Docks: Vec<(String, MonitorInfo)> = Vec::new();
		let Apply = |Docks: &mut Vec<(String, MonitorInfo)>, Now: &[Display], Switch: bool| {
			for C in reconcile(Docks, Now, Switch) {
				match C {
					Change::Close(N) => Docks.retain(|(K, _)| *K != N),
					Change::Refresh(N) => {
						if let (Some(D), Some(Slot)) = (Now.iter().find(|D| D.name == N), Docks.iter_mut().find(|(K, _)| *K == N)) {
							Slot.1 = D.info;
						}
					}
					Change::Open(N) => {
						if let Some(D) = Now.iter().find(|D| D.name == N) {
							Docks.push((N, D.info));
						}
					}
				}
			}
			Docks.iter().map(|(N, _)| N.clone()).collect::<Vec<_>>()
		};
		assert!(Apply(&mut Docks, &[primary()], true).is_empty(), "one monitor: today's dock");
		assert_eq!(Apply(&mut Docks, &[primary(), portrait()], true), [portrait().name]);
		assert_eq!(Apply(&mut Docks, &[primary(), portrait(), third()], true), [portrait().name, third().name]);
		assert_eq!(Apply(&mut Docks, &[primary(), third()], true), [third().name]);
		assert!(Apply(&mut Docks, &[primary(), third()], false).is_empty(), "the switch off: one dock again");

	}

	#[test]
	fn every_dock_shows_every_window_by_default() {

		assert_eq!(AppsWhere::default(), AppsWhere::Everywhere);
		for M in [Some(1), Some(2), None] {
			assert!(keep_window(AppsWhere::Everywhere, M, 1));
		}
		let Groups = vec![("a".to_string(), vec![10, 11]), ("b".to_string(), vec![12])];
		let Same = filter_groups(AppsWhere::Everywhere, 1, Groups.clone(), |_| panic!("no window is asked about"));
		assert_eq!(Same, Groups);

	}

	#[test]
	fn one_dock_always_shows_everything_whatever_the_setting() {

		assert_eq!(rule_for(1, AppsWhere::WindowMonitor, 77), (AppsWhere::Everywhere, 0), "one monitor: nothing is asked about any window");
		assert_eq!(rule_for(0, AppsWhere::WindowMonitor, 77), (AppsWhere::Everywhere, 0));
		assert_eq!(rule_for(2, AppsWhere::WindowMonitor, 77), (AppsWhere::WindowMonitor, 77));
		assert_eq!(rule_for(2, AppsWhere::Everywhere, 77), (AppsWhere::Everywhere, 77));

	}

	#[test]
	fn a_dock_that_comes_gets_a_state_and_the_ones_that_stay_keep_theirs() {

		assert_eq!(new_ids(&[0u32], &[0, 1, 2]), [1, 2]);
		assert_eq!(new_ids(&[0u32, 1], &[0, 2]), [2]);
		assert!(new_ids(&[0u32, 1], &[0, 1]).is_empty());
		assert!(new_ids::<u32>(&[0], &[]).is_empty());

	}

	#[test]
	fn with_the_window_rule_an_app_is_where_its_window_is() {

		let On = |W: &i32| Some(if *W < 12 { 1isize } else { 2 });
		let Groups = vec![("browser".to_string(), vec![10, 12]), ("editor".to_string(), vec![11]), ("player".to_string(), vec![13])];
		let One = filter_groups(AppsWhere::WindowMonitor, 1, Groups.clone(), On);
		assert_eq!(One, vec![("browser".to_string(), vec![10]), ("editor".to_string(), vec![11])], "an app with windows on both monitors is on both, with its own windows");
		let Two = filter_groups(AppsWhere::WindowMonitor, 2, Groups, On);
		assert_eq!(Two, vec![("browser".to_string(), vec![12]), ("player".to_string(), vec![13])]);

	}

	#[test]
	fn a_window_that_moves_to_the_other_monitor_takes_its_app_with_it_at_the_next_list() {

		let Groups = vec![("editor".to_string(), vec![11])];
		let Before = filter_groups(AppsWhere::WindowMonitor, 1, Groups.clone(), |_| Some(1));
		let AfterHere = filter_groups(AppsWhere::WindowMonitor, 1, Groups.clone(), |_| Some(2));
		let AfterThere = filter_groups(AppsWhere::WindowMonitor, 2, Groups, |_| Some(2));
		assert_eq!(Before.len(), 1);
		assert!(AfterHere.is_empty(), "gone from the first monitor's dock");
		assert_eq!(AfterThere.len(), 1, "on the second monitor's dock");

	}

	#[test]
	fn a_window_whose_monitor_cannot_be_told_stays_on_every_dock() {

		let Groups = vec![("a".to_string(), vec![1])];
		assert_eq!(filter_groups(AppsWhere::WindowMonitor, 1, Groups.clone(), |_| None).len(), 1);
		assert_eq!(filter_groups(AppsWhere::WindowMonitor, 2, Groups, |_| None).len(), 1);

	}

	const HOME: u32 = 0;

	fn rects() -> Vec<(u32, Rect)> {
		vec![(0, Rect::new(0, 0, 2560, 1440)), (1, Rect::new(2560, -618, 4000, 1942))]
	}

	#[test]
	fn a_panel_opens_on_the_monitor_whose_island_was_pressed() {

		assert_eq!(panel_target(Some(&1), Some((100, 100)), &rects(), &HOME), 1, "the island wins over the pointer");
		assert_eq!(panel_target(Some(&0), Some((3000, 100)), &rects(), &HOME), 0);

	}

	#[test]
	fn the_windows_key_opens_start_on_the_monitor_that_has_the_pointer() {

		assert_eq!(panel_target(None, Some((100, 900)), &rects(), &HOME), 0);
		assert_eq!(panel_target(None, Some((3000, -600)), &rects(), &HOME), 1);
		assert_eq!(panel_target(None, Some((2559, 5)), &rects(), &HOME), 0, "the edge pixel belongs to the left monitor");
		assert_eq!(panel_target(None, Some((2560, 5)), &rects(), &HOME), 1);

	}

	#[test]
	fn a_panel_with_no_pointer_or_a_pointer_on_no_monitor_or_an_island_that_is_gone_opens_on_the_home_monitor() {

		assert_eq!(panel_target(None, None, &rects(), &HOME), 0);
		assert_eq!(panel_target(None, Some((-5000, 0)), &rects(), &HOME), 0);
		assert_eq!(panel_target(Some(&9), Some((3000, 0)), &rects(), &HOME), 1, "an island that is gone is not pressed: the pointer decides");
		assert_eq!(panel_target(Some(&9), None, &rects(), &HOME), 0);

	}

	#[test]
	fn a_tap_of_the_windows_key_closes_start_wherever_the_pointer_is_and_opens_it_where_the_pointer_is() {

		let Target = key_target(Some(0u32), 1u32);
		assert_eq!(Target, 0);
		assert_eq!(panel_request(Some((&"start", &0u32)), (&"start", &Target)), PanelAction::Close, "it closes, it does not slide to the other monitor");
		let Target = key_target(None, 1u32);
		assert_eq!(panel_request::<&str, u32>(None, (&"start", &Target)), PanelAction::Open);
		assert_eq!(Target, 1);

	}

	#[test]
	fn one_panel_at_a_time_over_all_monitors() {

		assert_eq!(panel_request::<&str, u32>(None, (&"start", &0)), PanelAction::Open);
		assert_eq!(panel_request(Some((&"start", &0)), (&"start", &0)), PanelAction::Close);
		assert_eq!(panel_request(Some((&"start", &0)), (&"start", &1)), PanelAction::MoveTo);
		assert_eq!(panel_request(Some((&"start", &0)), (&"calendar", &0)), PanelAction::Open);
		assert_eq!(panel_request(Some((&"start", &0)), (&"calendar", &1)), PanelAction::Open);

	}
}
