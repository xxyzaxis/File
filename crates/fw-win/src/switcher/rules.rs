use std::collections::HashMap;

pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

pub const CLOAKED_APP: u32 = 1;
pub const CLOAKED_SHELL: u32 = 2;
pub const CLOAKED_INHERITED: u32 = 4;

pub fn is_speck(Width: i32, Height: i32) -> bool {
	(1..=8i32).contains(&Width) && (1..=8i32).contains(&Height)
}

static SEEN_REAL: std::sync::Mutex<Option<std::collections::HashSet<isize>>> = std::sync::Mutex::new(None);

pub fn seen_at_real_size(Hwnd: isize, Width: i32, Height: i32) -> bool {

	let mut Seen = SEEN_REAL.lock().unwrap_or_else(|P| P.into_inner());
	let Set = Seen.get_or_insert_with(Default::default);
	if Width > 8i32 && Height > 8i32 {
		if Set.len() >= 4096usize && !Set.contains(&Hwnd) {
			Set.clear();
		}
		Set.insert(Hwnd);
		return true;
	}
	Set.contains(&Hwnd)

}

const NEVER_CLASSES: &[&str] = &[
	"Progman",
	"WorkerW",
	"Shell_TrayWnd",
	"Shell_SecondaryTrayWnd",
	"Windows.UI.Core.CoreWindow",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowFacts {
	pub hwnd: isize,
	pub visible: bool,
	pub off_taskbar: bool,
	pub ex_style: u32,
	pub root_owner: isize,
	pub last_popup: isize,
	pub cloak: u32,
	pub minimized: bool,
	pub title: String,
	pub class: String,
	pub width: i32,
	pub height: i32,
	pub seen_real: bool,
	pub pid: u32,
	pub shell_window: bool,
	pub last_used: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
	Current,
	Other,
	Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
	NotVisible,
	OurShellWindow,
	NeverListed,
	NoActivate,
	ZeroSize,
	NotTheLastPopup,
	CloakedByApp,
	Untitled,
	CloakedNotMinimized,
	DesktopUnknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pre {
	Listed,
	NeedsDesktop,
	Skip(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	Listed,
	Suspended,
	OtherDesktop,
	Skip(Why),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
	pub other_desktops: bool,
}

fn is_tool(F: &WindowFacts) -> bool {
	F.ex_style & WS_EX_TOOLWINDOW != 0 && F.ex_style & WS_EX_APPWINDOW == 0
}

fn walk_visible(F: &WindowFacts) -> bool {
	F.visible && !F.off_taskbar && !is_tool(F) && F.cloak & CLOAKED_APP == 0
}

fn ends_on_itself(F: &WindowFacts, Index: &HashMap<isize, &WindowFacts>) -> bool {

	let App = F.ex_style & WS_EX_APPWINDOW != 0;
	let Start = if App || F.root_owner == 0 { F.hwnd } else { F.root_owner };
	let mut Walk = Start;
	let mut Found = Walk;
	for _ in 0..32 {
		let Popup = match Index.get(&Walk) {
			Some(W) if W.last_popup != 0 => W.last_popup,
			_ => Walk,
		};
		Found = Popup;
		if Popup == Walk {
			break;
		}
		if Index.get(&Popup).is_some_and(|P| walk_visible(P)) {
			break;
		}
		Walk = Popup;
	}
	let Entry = if Index.get(&Found).is_some_and(|W| walk_visible(W)) { Found } else { Start };
	Entry == F.hwnd

}

pub fn pre(F: &WindowFacts, Index: &HashMap<isize, &WindowFacts>) -> Pre {

	if F.shell_window {
		return Pre::Skip(Why::OurShellWindow);
	}
	if !F.visible {
		return Pre::Skip(Why::NotVisible);
	}
	if F.off_taskbar || NEVER_CLASSES.iter().any(|C| F.class.eq_ignore_ascii_case(C)) {
		return Pre::Skip(Why::NeverListed);
	}
	if F.ex_style & WS_EX_NOACTIVATE != 0 && F.ex_style & WS_EX_APPWINDOW == 0 {
		return Pre::Skip(Why::NoActivate);
	}
	if !F.minimized && (F.width <= 0 || F.height <= 0) {
		return Pre::Skip(Why::ZeroSize);
	}
	if !F.minimized && is_speck(F.width, F.height) && !F.seen_real {
		return Pre::Skip(Why::NeverListed);
	}
	if F.cloak & CLOAKED_APP != 0 {
		return Pre::Skip(Why::CloakedByApp);
	}
	if is_tool(F) || !ends_on_itself(F, Index) {
		return Pre::Skip(if is_tool(F) { Why::NeverListed } else { Why::NotTheLastPopup });
	}
	if F.cloak & (CLOAKED_SHELL | CLOAKED_INHERITED) != 0 {
		if F.title.trim().is_empty() {
			return Pre::Skip(Why::Untitled);
		}
		return Pre::NeedsDesktop;
	}
	Pre::Listed

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chosen {
	pub index: usize,
	pub suspended: bool,
	pub other_desktop: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
	pub windows_seen: usize,
	pub listed: usize,
	pub minimized: usize,
	pub suspended: usize,
	pub on_other_desktop: usize,
	pub cloaked_by_app: usize,
	pub desktop_unknown: usize,
	pub cloaked_not_minimized: usize,
}

pub fn needing_desktop(Facts: &[WindowFacts]) -> Vec<isize> {

	let Index: HashMap<isize, &WindowFacts> = Facts.iter().map(|F| (F.hwnd, F)).collect();
	Facts.iter().filter(|F| pre(F, &Index) == Pre::NeedsDesktop).map(|F| F.hwnd).collect()

}

pub fn verdict(Pre: Pre, Desktop: Desktop, Minimized: bool) -> Verdict {
	match Pre {
		Pre::Listed => Verdict::Listed,
		Pre::Skip(W) => Verdict::Skip(W),
		Pre::NeedsDesktop => match Desktop {
			Desktop::Current if Minimized => Verdict::Suspended,
			Desktop::Current => Verdict::Skip(Why::CloakedNotMinimized),
			Desktop::Other => Verdict::OtherDesktop,
			Desktop::Unknown => Verdict::Skip(Why::DesktopUnknown),
		},
	}
}

pub fn select(Facts: &[WindowFacts], Desktops: &HashMap<isize, Desktop>, Opts: Options) -> (Vec<Chosen>, Counts) {

	let Index: HashMap<isize, &WindowFacts> = Facts.iter().map(|F| (F.hwnd, F)).collect();
	let mut Out = Vec::new();
	let mut Counts = Counts { windows_seen: Facts.len(), ..Counts::default() };
	for (I, F) in Facts.iter().enumerate() {
		let P = pre(F, &Index);
		let V = verdict(P, Desktops.get(&F.hwnd).copied().unwrap_or(Desktop::Unknown), F.minimized);
		match V {
			Verdict::Listed => Out.push(Chosen { index: I, suspended: false, other_desktop: false }),
			Verdict::Suspended => {
				Counts.suspended += 1;
				Out.push(Chosen { index: I, suspended: true, other_desktop: false });
			}
			Verdict::OtherDesktop => {
				Counts.on_other_desktop += 1;
				if Opts.other_desktops {
					Out.push(Chosen { index: I, suspended: true, other_desktop: true });
				}
			}
			Verdict::Skip(Why::CloakedByApp) => Counts.cloaked_by_app += 1,
			Verdict::Skip(Why::DesktopUnknown) => Counts.desktop_unknown += 1,
			Verdict::Skip(Why::CloakedNotMinimized) => Counts.cloaked_not_minimized += 1,
			Verdict::Skip(_) => {}
		}
	}
	Out.sort_by_key(|C| Facts[C.index].ex_style & WS_EX_TOPMOST != 0 && !Facts[C.index].last_used);
	Counts.listed = Out.len();
	Counts.minimized = Out.iter().filter(|C| Facts[C.index].minimized).count();
	(Out, Counts)

}

pub fn promote_foreground(Chosen: &mut [Chosen], Facts: &[WindowFacts], ForegroundRoot: isize) -> bool {

	if ForegroundRoot == 0 {
		return false;
	}
	let Pos = Chosen.iter().position(|C| {
		let F = &Facts[C.index];
		F.hwnd == ForegroundRoot || F.root_owner == ForegroundRoot
	});
	match Pos {
		Some(P) => {
			if P > 0 {
				Chosen[..=P].rotate_right(1);
			}
			true
		}
		None => false,
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn win(Hwnd: isize, Title: &str) -> WindowFacts {
		WindowFacts { hwnd: Hwnd, visible: true, root_owner: Hwnd, last_popup: Hwnd, title: Title.into(), class: "App".into(), width: 800, height: 600, pid: Hwnd as u32, ..Default::default() }
	}

	fn list(Facts: &[WindowFacts]) -> Vec<isize> {
		list_with(Facts, &HashMap::new(), Options::default())
	}

	fn list_with(Facts: &[WindowFacts], Desktops: &HashMap<isize, Desktop>, Opts: Options) -> Vec<isize> {
		select(Facts, Desktops, Opts).0.iter().map(|C| Facts[C.index].hwnd).collect()
	}

	#[test]
	fn plain_windows_are_listed_in_the_order_given() {

		let F = [win(1, "a"), win(2, "b"), win(3, "c")];
		assert_eq!(list(&F), vec![1, 2, 3]);

	}

	#[test]
	fn invisible_windows_are_not_listed() {

		let mut Hidden = win(2, "hidden");
		Hidden.visible = false;
		assert_eq!(list(&[win(1, "a"), Hidden]), vec![1]);

	}

	#[test]
	fn a_tool_window_is_not_listed_but_appwindow_wins_over_toolwindow() {

		let mut Tool = win(1, "palette");
		Tool.ex_style = WS_EX_TOOLWINDOW;
		let mut Both = win(2, "forced");
		Both.ex_style = WS_EX_TOOLWINDOW | WS_EX_APPWINDOW;
		assert_eq!(list(&[Tool, Both]), vec![2]);

	}

	#[test]
	fn a_window_of_a_few_pixels_is_not_listed_whatever_its_styles_ask() {

		let mut Speck = win(1, "Raycast");
		Speck.ex_style = 0x080C_0080;
		(Speck.width, Speck.height) = (2, 2);
		assert_eq!(list(&[Speck, win(2, "a")]), vec![2]);

	}

	#[test]
	fn a_game_that_shrank_to_a_speck_stays_listed() {

		let mut Game = win(1, "League of Legends (TM) Client");
		Game.class = "RiotWindowClass".into();
		(Game.width, Game.height, Game.seen_real) = (1, 1, true);
		assert_eq!(list(&[Game, win(2, "a")]), vec![1, 2]);

	}

	#[test]
	fn a_window_seen_at_its_real_size_is_remembered() {

		let H = 0x7FFF_0001;
		assert!(!seen_at_real_size(H, 2, 2), "a speck from the start");
		assert!(seen_at_real_size(H, 1920, 1080));
		assert!(seen_at_real_size(H, 1, 1), "the same window shrunk");
		assert!(!seen_at_real_size(H + 1, 1, 1), "another window");

	}

	#[test]
	fn a_window_that_is_never_activated_is_not_listed() {

		let mut W = win(1, "toast");
		W.ex_style = WS_EX_NOACTIVATE;
		let mut Forced = win(2, "forced");
		Forced.ex_style = WS_EX_NOACTIVATE | WS_EX_APPWINDOW;
		assert_eq!(list(&[W, Forced]), vec![2]);

	}

	#[test]
	fn zero_size_helpers_are_not_listed_but_a_minimized_window_is() {

		let mut Helper = win(1, "helper");
		Helper.width = 0;
		Helper.height = 0;
		let mut Min = win(2, "minimized");
		Min.minimized = true;
		Min.width = 0;
		assert_eq!(list(&[Helper, Min]), vec![2]);

	}

	#[test]
	fn the_desktop_and_the_taskbar_are_never_listed() {

		let Mk = |H, Class: &str| WindowFacts { class: Class.into(), ..win(H, "x") };
		let F = [Mk(1, "Progman"), Mk(2, "WorkerW"), Mk(3, "Shell_TrayWnd"), Mk(4, "Shell_SecondaryTrayWnd"), Mk(5, "Notepad")];
		assert_eq!(list(&F), vec![5]);

	}

	#[test]
	fn our_own_shell_windows_are_never_listed() {

		let mut Island = win(1, "island");
		Island.shell_window = true;
		assert_eq!(list(&[Island, win(2, "files")]), vec![2]);

	}

	#[test]
	fn a_popup_taken_off_the_taskbar_does_not_displace_its_owner() {

		let Owner = WindowFacts { last_popup: 11, ..win(10, "Player") };
		let Lyrics = WindowFacts { root_owner: 10, off_taskbar: true, ..win(11, "Lyrics") };
		let Pet = WindowFacts { off_taskbar: true, ex_style: WS_EX_APPWINDOW, ..win(12, "Pet") };
		assert_eq!(list(&[Lyrics, Pet, Owner, win(20, "Editor")]), vec![10, 20]);

	}

	#[test]
	fn a_dialog_replaces_its_owner_as_the_entry_of_the_app() {

		let mut Owner = win(10, "Editor");
		Owner.last_popup = 11;
		let mut Dialog = win(11, "Save as");
		Dialog.root_owner = 10;
		Dialog.last_popup = 11;
		let F = [Dialog, Owner, win(20, "Browser")];
		assert_eq!(list(&F), vec![11, 20]);

	}

	#[test]
	fn with_the_dialog_closed_the_owner_is_the_entry_again() {

		let mut Owner = win(10, "Editor");
		Owner.last_popup = 10;
		let mut Dialog = win(11, "Save as");
		Dialog.visible = false;
		Dialog.root_owner = 10;
		let F = [Owner, Dialog];
		assert_eq!(list(&F), vec![10]);

	}

	#[test]
	fn an_invisible_last_popup_is_walked_past() {

		let mut Owner = win(10, "main");
		Owner.last_popup = 11;
		let mut Hidden = win(11, "hidden dialog");
		Hidden.visible = false;
		Hidden.root_owner = 10;
		Hidden.last_popup = 12;
		let mut Shown = win(12, "shown dialog");
		Shown.root_owner = 10;
		Shown.last_popup = 12;
		let F = [Shown, Hidden, Owner];
		assert_eq!(list(&F), vec![12]);

	}

	#[test]
	fn a_popup_that_is_a_tool_window_does_not_take_the_entry_from_its_owner() {

		let mut Owner = win(10, "main");
		Owner.last_popup = 11;
		let mut Palette = win(11, "palette");
		Palette.ex_style = WS_EX_TOOLWINDOW;
		Palette.root_owner = 10;
		Palette.last_popup = 11;
		let F = [Palette, Owner];
		assert_eq!(list(&F), vec![10]);

	}

	#[test]
	fn appwindow_makes_a_window_ownerless_for_the_walk() {

		let mut Owner = win(10, "main");
		Owner.last_popup = 10;
		let mut Child = win(11, "own button");
		Child.ex_style = WS_EX_APPWINDOW;
		Child.root_owner = 10;
		Child.last_popup = 11;
		assert_eq!(list(&[Child, Owner]), vec![11, 10]);

	}

	#[test]
	fn a_window_cloaked_by_its_own_app_is_not_listed_and_counted() {

		let mut W = win(1, "helper");
		W.cloak = CLOAKED_APP;
		let (Chosen, Counts) = select(&[W], &HashMap::new(), Options::default());
		assert!(Chosen.is_empty());
		assert_eq!(Counts.cloaked_by_app, 1);

	}

	#[test]
	fn a_shell_cloaked_minimized_window_on_this_desktop_is_a_suspended_app_and_is_kept() {

		let mut W = win(1, "Calculator");
		W.cloak = CLOAKED_SHELL;
		W.minimized = true;
		W.class = "ApplicationFrameWindow".into();
		let Facts = [W];
		assert_eq!(needing_desktop(&Facts), vec![1]);
		let Desktops = HashMap::from([(1, Desktop::Current)]);
		let (Chosen, Counts) = select(&Facts, &Desktops, Options::default());
		assert_eq!(Chosen, vec![Chosen { index: 0, suspended: true, other_desktop: false }]);
		assert_eq!((Counts.suspended, Counts.on_other_desktop, Counts.listed), (1, 0, 1));

	}

	#[test]
	fn a_shell_cloaked_window_on_this_desktop_that_is_not_minimized_is_no_window_to_switch_to() {

		let mut W = win(1, "Leftover");
		W.cloak = CLOAKED_SHELL;
		W.class = "ApplicationFrameWindow".into();
		let Facts = [W, win(2, "here")];
		let Desktops = HashMap::from([(1, Desktop::Current)]);
		let (Chosen, Counts) = select(&Facts, &Desktops, Options::default());
		assert_eq!(Chosen.iter().map(|c| Facts[c.index].hwnd).collect::<Vec<_>>(), vec![2]);
		assert_eq!((Counts.cloaked_not_minimized, Counts.suspended, Counts.listed), (1, 0, 1));
		let (Chosen, _) = select(&Facts, &Desktops, Options { other_desktops: true });
		assert_eq!(Chosen.len(), 1);

	}

	#[test]
	fn a_shell_cloaked_window_on_another_desktop_is_left_out_by_default_and_counted() {

		let mut W = win(1, "Document");
		W.cloak = CLOAKED_SHELL;
		let Facts = [W, win(2, "here")];
		let Desktops = HashMap::from([(1, Desktop::Other)]);
		let (Chosen, Counts) = select(&Facts, &Desktops, Options::default());
		assert_eq!(Chosen.len(), 1);
		assert_eq!(Counts.on_other_desktop, 1);
		let (Chosen, _) = select(&Facts, &Desktops, Options { other_desktops: true });
		assert_eq!(Chosen.len(), 2);
		assert!(Chosen[0].other_desktop);

	}

	#[test]
	fn when_the_desktop_cannot_be_told_a_cloaked_window_is_left_out() {

		let mut W = win(1, "Mystery");
		W.cloak = CLOAKED_SHELL;
		let (Chosen, Counts) = select(&[W], &HashMap::new(), Options::default());
		assert!(Chosen.is_empty());
		assert_eq!(Counts.desktop_unknown, 1);

	}

	#[test]
	fn a_cloaked_window_without_a_title_is_not_a_window_of_anything() {

		let mut W = win(1, "  ");
		W.cloak = CLOAKED_SHELL;
		let Facts = [W];
		assert!(needing_desktop(&Facts).is_empty(), "no need to ask");
		assert!(list(&Facts).is_empty());

	}

	#[test]
	fn the_hosted_core_window_of_a_store_app_is_not_listed_its_frame_is() {

		let mut Core = win(1, "Settings");
		Core.class = "Windows.UI.Core.CoreWindow".into();
		let mut Frame = win(2, "Settings");
		Frame.class = "ApplicationFrameWindow".into();
		assert_eq!(list(&[Core, Frame]), vec![2]);

	}

	#[test]
	fn only_the_windows_that_need_it_are_asked_about_their_desktop() {

		let Plain = win(1, "plain");
		let mut Cloaked = win(2, "cloaked");
		Cloaked.cloak = CLOAKED_SHELL;
		let mut Inherited = win(3, "dialog of an other-desktop app");
		Inherited.cloak = CLOAKED_INHERITED;
		let mut App = win(4, "helper");
		App.cloak = CLOAKED_APP;
		assert_eq!(needing_desktop(&[Plain, Cloaked, Inherited, App]), vec![2, 3]);

	}

	#[test]
	fn minimized_windows_are_listed_and_counted() {

		let mut M = win(1, "min");
		M.minimized = true;
		let (Chosen, Counts) = select(&[M, win(2, "up")], &HashMap::new(), Options::default());
		assert_eq!(Chosen.len(), 2);
		assert_eq!((Counts.minimized, Counts.listed, Counts.windows_seen), (1, 2, 2));

	}

	#[test]
	fn the_window_in_front_goes_first_whatever_the_z_order_says() {

		let Facts = [win(5, "above"), win(6, "other"), win(7, "current"), win(8, "older")];
		let (mut Chosen, _) = select(&Facts, &HashMap::new(), Options::default());
		assert!(promote_foreground(&mut Chosen, &Facts, 7));
		let Order: Vec<isize> = Chosen.iter().map(|C| Facts[C.index].hwnd).collect();
		assert_eq!(Order, vec![7, 5, 6, 8], "the others keep their order");

	}

	fn order_of(Facts: &[WindowFacts], Foreground: isize) -> Vec<isize> {

		let (mut Chosen, _) = select(Facts, &HashMap::new(), Options::default());
		promote_foreground(&mut Chosen, Facts, Foreground);
		Chosen.iter().map(|C| Facts[C.index].hwnd).collect()

	}

	fn topmost(mut W: WindowFacts) -> WindowFacts {

		W.ex_style |= WS_EX_TOPMOST;
		W

	}

	#[test]
	fn an_always_on_top_window_does_not_stand_between_two_windows_that_are_flipped() {

		let t = topmost(win(1, "pinned note"));
		let (a, b) = (win(2, "A"), win(3, "B"));
		assert_eq!(order_of(&[t.clone(), a.clone(), b.clone()], 2), vec![2, 3, 1], "the first Tab (index 1) is B");
		assert_eq!(order_of(&[t.clone(), b.clone(), a.clone()], 3), vec![3, 2, 1]);
		assert_eq!(order_of(&[t, a, b], 2), vec![2, 3, 1]);

	}

	#[test]
	fn an_always_on_top_window_that_is_in_front_is_first_and_the_others_keep_their_order() {

		let t = topmost(win(1, "pinned note"));
		assert_eq!(order_of(&[t, win(2, "A"), win(3, "B")], 1), vec![1, 2, 3]);

	}

	#[test]
	fn always_on_top_windows_come_after_the_ordinary_ones_and_keep_their_order_among_themselves() {

		let Facts = [topmost(win(1, "t1")), win(2, "a"), topmost(win(3, "t2")), win(4, "b")];
		let (Chosen, _) = select(&Facts, &HashMap::new(), Options::default());
		assert_eq!(Chosen.iter().map(|c| Facts[c.index].hwnd).collect::<Vec<_>>(), vec![2, 4, 1, 3]);

	}

	#[test]
	fn a_recorded_always_on_top_window_keeps_its_last_use_place() {

		let mut Game = topmost(win(1, "game"));
		Game.last_used = true;
		let mut Browser = win(2, "browser");
		Browser.last_used = true;
		let Facts = [Browser, Game, win(3, "chat")];
		assert_eq!(order_of(&Facts, 2), vec![2, 1, 3]);

	}

	#[test]
	fn the_foreground_that_is_a_dialog_promotes_the_entry_of_its_app() {

		let mut Owner = win(10, "main");
		Owner.last_popup = 11;
		let mut Dialog = win(11, "dialog");
		Dialog.root_owner = 10;
		Dialog.last_popup = 11;
		let Facts = [win(1, "top"), Dialog, Owner];
		let (mut Chosen, _) = select(&Facts, &HashMap::new(), Options::default());
		promote_foreground(&mut Chosen, &Facts, 10);
		assert_eq!(Facts[Chosen[0].index].hwnd, 11);

	}

	#[test]
	fn no_foreground_or_an_unlisted_one_changes_nothing() {

		let Facts = [win(1, "a"), win(2, "b")];
		let (mut Chosen, _) = select(&Facts, &HashMap::new(), Options::default());
		let Before = Chosen.clone();
		assert!(!promote_foreground(&mut Chosen, &Facts, 0), "no foreground: the first card is not the window in front");
		assert!(!promote_foreground(&mut Chosen, &Facts, 99), "a foreground that is not listed (the dock, a panel) likewise");
		assert_eq!(Chosen, Before);
		assert!(promote_foreground(&mut Chosen, &Facts, 1), "the first window in front stays first and is found");

	}

	#[test]
	fn a_corrupt_popup_chain_cannot_loop() {

		let mut a = win(1, "a");
		a.last_popup = 2;
		let mut b = win(2, "b");
		b.root_owner = 1;
		b.last_popup = 3;
		b.visible = false;
		let mut C = win(3, "c");
		C.root_owner = 1;
		C.last_popup = 2;
		C.visible = false;
		assert_eq!(list(&[a, b, C]), vec![1]);

	}
}
