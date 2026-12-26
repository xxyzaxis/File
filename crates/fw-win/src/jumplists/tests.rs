use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::destlist::DestEntry;
use super::fixture::{L, automatic_file, custom_file, lnk};
use super::lnk::{AutoList, Disk, LinkFacts};
use super::*;

struct FakeDisk(HashSet<PathBuf>);
impl Disk for FakeDisk {
	fn exists(&self, P: &Path) -> bool {
		self.0.contains(P)
	}
}

struct Fake {
	files: HashMap<(String, String), Vec<u8>>,
	disk: FakeDisk,
	docs_recent: Option<Vec<LinkFacts>>,
	docs_frequent: Option<Vec<LinkFacts>>,
	asked: RefCell<Vec<String>>,
	slow_links: bool,
	hang_links: bool,
	links_calls: RefCell<Vec<(Duration, usize)>>,
	torn_once: RefCell<HashSet<(String, String)>>,
	file_reads: RefCell<usize>,
}

impl Fake {
	fn new(Existing: &[&str]) -> Self {
		Fake {
			files: HashMap::new(),
			disk: FakeDisk(Existing.iter().map(PathBuf::from).collect()),
			docs_recent: None,
			docs_frequent: None,
			asked: RefCell::new(Vec::new()),
			slow_links: false,
			hang_links: false,
			links_calls: RefCell::new(Vec::new()),
			torn_once: RefCell::new(HashSet::new()),
			file_reads: RefCell::new(0),
		}
	}
	fn put(&mut self, Ext: &str, IdText: &str, Bytes: Vec<u8>) {
		self.files.insert((Ext.to_string(), appid::file_stem(appid::app_id(IdText))), Bytes);
	}
}

impl Backend for Fake {
	fn file(&self, Extension: &str, Stem: &str) -> Option<Vec<u8>> {

		*self.file_reads.borrow_mut() += 1;
		let Key = (Extension.to_string(), Stem.to_string());
		let Whole = self.files.get(&Key).cloned()?;
		if self.torn_once.borrow_mut().remove(&Key) {
			return Some(Whole[..Whole.len().min(200)].to_vec());
		}
		Some(Whole)

	}
	fn links(&self, Blobs: Vec<Vec<u8>>, Within: Duration) -> Option<Vec<Option<LinkFacts>>> {

		self.links_calls.borrow_mut().push((Within, Blobs.len()));
		if self.hang_links {
			std::thread::sleep(Within);
			return None;
		}
		if self.slow_links {
			return None;
		}
		crate::sta::call(Within.max(Duration::from_secs(10)), move || lnk::read_links(&Blobs))

	}
	fn documents(&self, AppId: &str, Which: AutoList, _wanted: u32, _within: Duration) -> Option<anyhow::Result<Vec<LinkFacts>>> {

		self.asked.borrow_mut().push(AppId.to_string());
		let v = if Which == AutoList::Recent { &self.docs_recent } else { &self.docs_frequent };
		Some(v.clone().ok_or_else(|| anyhow::anyhow!("no list")))

	}
	fn disk(&self) -> &dyn Disk {
		&self.disk
	}
	fn known_folders(&self) -> Vec<(String, PathBuf)> {
		vec![("{6D809377-6AF0-444B-8957-A3773F02200E}".into(), PathBuf::from(r"C:\Program Files"))]
	}
}

fn e(Number: u32, Pin: Option<u32>, LastUsed: u64, path: &str) -> DestEntry {
	DestEntry { number: Number, pin: Pin, last_used: LastUsed, uses: 1, path: path.into() }
}

fn doc(path: &str) -> L {
	L { target: Some(path.into()), ..Default::default() }
}

fn facts_of(path: &str) -> LinkFacts {
	LinkFacts { target: Some(path.into()), ..Default::default() }
}

#[test]
fn shell_links_built_by_hand_load_from_memory_with_everything_the_item_needs() {

	let Full = L {
		target: Some(r"C:\Windows\System32\notepad.exe".into()),
		args: Some("--new-window".into()),
		working_dir: Some(r"C:\Work".into()),
		icon: Some((r"%SystemRoot%\System32\shell32.dll".into(), 5)),
		title: Some("Yeni pencere".into()),
		aumid: Some("Vendor.App".into()),
		separator: false,
	};
	let Sep = L { separator: true, ..Default::default() };
	let Blobs = vec![lnk(&Full), lnk(&Sep), vec![1, 2, 3], lnk(&doc(r"C:\docs\a.txt"))];
	let Facts = crate::sta::call(Duration::from_secs(20), move || lnk::read_links(&Blobs)).unwrap();
	assert_eq!(Facts.len(), 4);
	let F = Facts[0].clone().expect("the full link loads");
	assert_eq!(F.target.as_deref(), Some(Path::new(r"C:\Windows\System32\notepad.exe")));
	assert_eq!(F.arguments, "--new-window");
	assert_eq!(F.working_dir.as_deref(), Some(Path::new(r"C:\Work")));
	assert_eq!(F.title.as_deref(), Some("Yeni pencere"));
	assert_eq!(F.aumid.as_deref(), Some("Vendor.App"));
	let (Icon, Index) = F.icon.expect("an icon location");
	assert_eq!(Index, 5);
	assert!(Icon.to_string_lossy().to_lowercase().ends_with(r"system32\shell32.dll") && !Icon.to_string_lossy().contains('%'), "variables expanded: {Icon:?}");
	assert!(Facts[1].as_ref().expect("the separator loads").separator);
	assert!(Facts[2].is_none(), "three bytes are not a shell link");
	assert_eq!(Facts[3].as_ref().unwrap().target.as_deref(), Some(Path::new(r"C:\docs\a.txt")));

}

#[test]
fn an_app_with_an_aumid_reads_its_pins_tasks_and_categories_from_its_two_files() {

	let Id = "Vendor.App";
	let mut Be = Fake::new(&[r"C:\docs\pin2.txt", r"C:\docs\pin1.txt", r"C:\Apps\app.exe", r"C:\docs\fold"]);
	Be.put(
		appid::AUTOMATIC_EXT,
		Id,
		automatic_file(3, &[
			(e(1, None, 900, r"C:\docs\recent.txt"), Some(doc(r"C:\docs\recent.txt"))),
			(e(2, Some(1), 100, r"C:\docs\pin2.txt"), Some(doc(r"C:\docs\pin2.txt"))),
			(e(3, Some(0), 100, r"C:\docs\pin1.txt"), Some(doc(r"C:\docs\pin1.txt"))),
			(e(4, Some(2), 100, r"C:\docs\gone.txt"), Some(doc(r"C:\docs\gone.txt"))),
			(e(5, Some(3), 100, r"C:\docs\fold"), None),
		]),
	);
	let Task = |T: &str, A: &str| L { target: Some(r"C:\Apps\app.exe".into()), args: Some(A.into()), title: Some(T.into()), ..Default::default() };
	Be.put(
		appid::CUSTOM_EXT,
		Id,
		custom_file(&[
			(CategoryKind::Recent, vec![]),
			(CategoryKind::Named("Sık kullanılanlar".into()), vec![Task("Birinci", "--one"), L { separator: true, ..Default::default() }, Task("İkinci", "--two"), Task("Birinci again", "--one")]),
			(CategoryKind::Tasks, vec![L { separator: true, ..Default::default() }, Task("Yeni pencere", "--new-window"), Task("Gizli", "--incognito")]),
		]),
	);
	Be.docs_recent = Some(vec![facts_of(r"C:\docs\pin1.txt")]);
	Be.docs_frequent = Some(vec![]);
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(10));

	assert_eq!(Rep.matched, Some(appid::Form::Aumid));
	assert!(Rep.automatic_file && Rep.custom_file);
	assert_eq!((Rep.destlist_version, Rep.destlist_entries, Rep.custom_complete), (Some(3), 5, Some(true)));
	assert_eq!(List.which, Which::Recent);

	let Titles: Vec<&str> = List.pinned.iter().map(|I| I.title.as_str()).collect();
	assert_eq!(Titles, vec!["pin1.txt", "pin2.txt", "fold"]);
	assert_eq!(List.pinned[0].target, JumpTarget::File(r"C:\docs\pin1.txt".into()));

	assert_eq!(List.tasks.iter().map(|T| T.title.as_str()).collect::<Vec<_>>(), vec!["Yeni pencere", "Gizli"]);
	assert_eq!(List.tasks[0].target, JumpTarget::Link { program: r"C:\Apps\app.exe".into(), arguments: "--new-window".into(), working_dir: None, aumid: None });

	assert_eq!(List.custom.len(), 1);
	assert_eq!(List.custom[0].name, "Sık kullanılanlar");
	let Kinds: Vec<&str> = List.custom[0].items.iter().map(|I| if I.target == JumpTarget::Separator { "-" } else { I.title.as_str() }).collect();
	assert_eq!(Kinds, vec!["Birinci", "-", "İkinci"]);

	assert!(List.recent.is_empty(), "{:?}", List.recent);
	assert!(Rep.recent_answered && Rep.frequent_answered);
	assert_eq!(Be.asked.borrow().as_slice(), [Id, Id], "the shell was asked with the explicit id as it is written");

}

#[test]
fn recent_and_frequent_come_from_the_shell_and_the_limit_cuts_each_part() {

	let Id = "Vendor.Viewer";
	let mut Be = Fake::new(&["C:\\a.txt", "C:\\b.txt", "C:\\c.txt", "C:\\d.txt", "C:\\e.txt"]);
	Be.put(appid::AUTOMATIC_EXT, Id, automatic_file(3, &[]));
	Be.put(appid::CUSTOM_EXT, Id, custom_file(&[(CategoryKind::Frequent, vec![])]));
	Be.docs_recent = Some(["C:\\a.txt", "C:\\b.txt", "C:\\c.txt", "C:\\gone.txt", "C:\\d.txt"].iter().map(|P| facts_of(P)).collect());
	Be.docs_frequent = Some(vec![facts_of("C:\\e.txt"), facts_of("C:\\e.txt")]);
	let (List, _) = read_detailed(&Be, &AppKey::from_aumid(Id), 3, Duration::from_secs(10));
	assert_eq!(List.which, Which::Frequent);
	assert_eq!(List.recent.len(), 3, "cut to the limit; the dead one does not count");
	assert_eq!(List.frequent.len(), 1, "a repeat is one item");
	assert_eq!(List.automatic(), &List.frequent[..]);

}

#[test]
fn when_the_shell_cannot_give_recent_the_files_newest_entries_stand_in() {

	let Id = "Vendor.Notes";
	let mut Be = Fake::new(&["C:\\old.txt", "C:\\new.txt"]);
	Be.put(
		appid::AUTOMATIC_EXT,
		Id,
		automatic_file(3, &[(e(1, None, 100, "C:\\old.txt"), Some(doc("C:\\old.txt"))), (e(2, None, 900, "C:\\new.txt"), Some(doc("C:\\new.txt")))]),
	);
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(10));
	assert!(!Rep.recent_answered);
	assert_eq!(List.recent.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), vec!["new.txt", "old.txt"], "newest first");
	assert!(List.frequent.is_empty());
	assert_eq!(List.which, Which::Unknown);

}

#[test]
fn a_program_without_an_aumid_is_found_by_its_known_folder_path_and_an_unknown_app_is_empty() {

	let mut Be = Fake::new(&[r"C:\Program Files\V\v.exe", "C:\\x.txt"]);
	Be.put(appid::AUTOMATIC_EXT, r"{6D809377-6AF0-444B-8957-A3773F02200E}\V\v.exe", automatic_file(3, &[(e(1, Some(0), 5, "C:\\x.txt"), Some(doc("C:\\x.txt")))]));
	let Key = AppKey::from_exe(r"c:\program files\v\v.exe");
	let (List, Rep) = read_detailed(&Be, &Key, 10, Duration::from_secs(10));
	assert_eq!(Rep.matched, Some(appid::Form::KnownFolderPath), "the lower-case spelling of the path is the same app");
	assert_eq!(List.pinned.len(), 1);
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid("Nobody.Home"), 10, Duration::from_secs(10));
	assert!(List.is_empty() && Rep.matched.is_none() && !Rep.automatic_file);
	assert!(read_detailed(&Be, &AppKey::default(), 10, Duration::from_secs(10)).0.is_empty());
	assert!(read_detailed(&Be, &Key, 0, Duration::from_secs(10)).0.is_empty());

}

#[test]
fn a_shell_that_does_not_answer_in_time_gives_what_is_known_and_says_so() {

	let Id = "Vendor.Slow";
	let mut Be = Fake::new(&["C:\\x.txt"]);
	Be.slow_links = true;
	Be.put(appid::AUTOMATIC_EXT, Id, automatic_file(3, &[(e(1, Some(0), 5, "C:\\x.txt"), Some(doc("C:\\x.txt")))]));
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(10));
	assert!(Rep.out_of_time);
	assert_eq!(List.pinned.len(), 1);
	assert_eq!(List.pinned[0].title, "x.txt");

}

#[test]
fn damaged_files_give_an_empty_list_and_never_panic() {

	let Id = "Vendor.Broken";
	let mut Be = Fake::new(&[]);
	Be.put(appid::AUTOMATIC_EXT, Id, vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 1, 2, 3]);
	Be.put(appid::CUSTOM_EXT, Id, vec![2, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 7]);
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(10));
	assert!(List.is_empty());
	assert_eq!(Rep.destlist_version, None);
	assert_eq!(Rep.custom_complete, Some(false));

}

#[test]
fn the_dock_s_identities_make_keys() {

	let App = |Key: &str, Launch: Option<Launch>| DockApp { key: Key.into(), name: String::new(), pinned: false, launch: Launch, icon: IconSource::Window(0), windows: vec![], active: false };
	assert_eq!(AppKey::from_dock_app(&App("vendor.app", None)), AppKey::from_aumid("vendor.app"));
	assert_eq!(AppKey::from_dock_app(&App(r"c:\apps\a.exe", None)), AppKey::from_exe(r"c:\apps\a.exe"));
	assert!(AppKey::from_dock_app(&App("pid:42", None)).is_empty());
	let WithLaunch = AppKey::from_dock_app(&App("vendor.app", Some(Launch::Exe { path: r"C:\a\b.exe".into(), args: String::new() })));
	assert_eq!(WithLaunch, AppKey { aumid: Some("vendor.app".into()), exe: Some(r"C:\a\b.exe".into()) });

}

struct Recording(RefCell<Vec<Launch>>, RefCell<Vec<(String, String)>>);
impl Starter for Recording {
	fn start(&self, l: &Launch) -> anyhow::Result<()> {

		self.0.borrow_mut().push(l.clone());
		Ok(())

	}
	fn start_packaged_with(&self, Aumid: &str, Arguments: &str) -> anyhow::Result<()> {

		self.1.borrow_mut().push((Aumid.to_string(), Arguments.to_string()));
		Ok(())

	}
}

#[test]
fn choosing_an_item_starts_what_the_dock_s_launcher_understands_and_a_separator_starts_nothing() {

	let Item = |Target| JumpItem { title: "t".into(), icon: None, target: Target };
	let Rec = Recording(RefCell::new(Vec::new()), RefCell::new(Vec::new()));
	open_with(&Rec, &Item(JumpTarget::File(r"C:\a.txt".into()))).unwrap();
	open_with(&Rec, &Item(JumpTarget::Link { program: r"C:\p.exe".into(), arguments: "-x".into(), working_dir: Some(r"C:\w".into()), aumid: None })).unwrap();
	open_with(&Rec, &Item(JumpTarget::Link { program: PathBuf::new(), arguments: String::new(), working_dir: None, aumid: Some("V.A_x!App".into()) })).unwrap();
	assert!(open_with(&Rec, &Item(JumpTarget::Separator)).is_err());
	assert!(open_with(&Rec, &Item(JumpTarget::Link { program: PathBuf::new(), arguments: String::new(), working_dir: None, aumid: None })).is_err());
	assert_eq!(
		Rec.0.borrow().as_slice(),
		[Launch::Link(r"C:\a.txt".into()), Launch::Exe { path: r"C:\p.exe".into(), args: "-x".into() }, Launch::Packaged("V.A_x!App".into())]
	);

}

#[test]
fn tidy_drops_repeats_and_stray_separators_and_counts_only_items() {

	let It = |T: &str| JumpItem { title: T.into(), icon: None, target: JumpTarget::File(T.into()) };
	let Sep = || JumpItem { title: String::new(), icon: None, target: JumpTarget::Separator };
	let Out = tidy(vec![Sep(), It("a"), Sep(), Sep(), It("b"), It("a"), Sep(), It("c"), It("d"), Sep()], 3);
	let Shape: Vec<&str> = Out.iter().map(|I| if I.target == JumpTarget::Separator { "-" } else { I.title.as_str() }).collect();
	assert_eq!(Shape, vec!["a", "-", "b", "-", "c"]);

}

#[test]
fn a_packaged_task_with_arguments_hands_them_to_the_activation_call() {

	let Rec = Recording(RefCell::new(Vec::new()), RefCell::new(Vec::new()));
	let Task = |Arguments: &str| JumpItem {
		title: "New window".into(),
		icon: None,
		target: JumpTarget::Link { program: PathBuf::new(), arguments: Arguments.into(), working_dir: None, aumid: Some("V.A_x!App".into()) },
	};
	open_with(&Rec, &Task("--new-window")).unwrap();
	assert_eq!(Rec.1.borrow().as_slice(), [("V.A_x!App".to_string(), "--new-window".to_string())]);
	assert!(Rec.0.borrow().is_empty(), "not started a second time without them");
	open_with(&Rec, &Task("")).unwrap();
	assert_eq!(Rec.0.borrow().as_slice(), [Launch::Packaged("V.A_x!App".into())]);
	let Both = JumpItem { title: "t".into(), icon: None, target: JumpTarget::Link { program: r"C:\p.exe".into(), arguments: "-x".into(), working_dir: None, aumid: Some("V.A_x!App".into()) } };
	open_with(&Rec, &Both).unwrap();
	assert_eq!(Rec.0.borrow().last(), Some(&Launch::Exe { path: r"C:\p.exe".into(), args: "-x".into() }));
	assert_eq!(Rec.1.borrow().len(), 1);

}

#[test]
fn a_custom_list_that_names_neither_category_shows_no_automatic_items_and_no_custom_list_shows_recent() {

	let Task = L { target: Some(r"C:\Apps\app.exe".into()), title: Some("Yeni".into()), ..Default::default() };
	let RecentDoc = e(1, None, 900, r"C:\docs\r.txt");
	let mut Be = Fake::new(&[r"C:\Apps\app.exe", r"C:\docs\r.txt"]);
	Be.docs_recent = Some(vec![facts_of(r"C:\docs\r.txt")]);
	Be.docs_frequent = Some(vec![]);
	Be.put(appid::AUTOMATIC_EXT, "Vendor.Tasks", automatic_file(3, &[(RecentDoc.clone(), Some(doc(r"C:\docs\r.txt")))]));
	Be.put(appid::CUSTOM_EXT, "Vendor.Tasks", custom_file(&[(CategoryKind::Tasks, vec![Task.clone()])]));
	let (List, _) = read_detailed(&Be, &AppKey::from_aumid("Vendor.Tasks"), 10, Duration::from_secs(10));
	assert_eq!(List.which, Which::Neither);
	assert_eq!(List.tasks.len(), 1);
	assert_eq!(List.recent.len(), 1, "what the shell listed is still in the list");
	assert!(List.automatic().is_empty(), "but the taskbar would not show it");
	Be.put(appid::AUTOMATIC_EXT, "Vendor.Plain", automatic_file(3, &[(RecentDoc.clone(), Some(doc(r"C:\docs\r.txt")))]));
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid("Vendor.Plain"), 10, Duration::from_secs(10));
	assert!(!Rep.custom_file);
	assert_eq!(List.which, Which::Unknown);
	assert_eq!(List.automatic().len(), 1);
	Be.put(appid::AUTOMATIC_EXT, "Vendor.Cleared", automatic_file(3, &[(RecentDoc, Some(doc(r"C:\docs\r.txt")))]));
	Be.put(appid::CUSTOM_EXT, "Vendor.Cleared", vec![0; 24]);
	let (List, _) = read_detailed(&Be, &AppKey::from_aumid("Vendor.Cleared"), 10, Duration::from_secs(10));
	assert_eq!(List.which, Which::Unknown);
	assert_eq!(List.automatic().len(), 1);
	Be.put(appid::AUTOMATIC_EXT, "Vendor.Both", automatic_file(3, &[]));
	Be.put(appid::CUSTOM_EXT, "Vendor.Both", custom_file(&[(CategoryKind::Tasks, vec![Task]), (CategoryKind::Recent, vec![]), (CategoryKind::Frequent, vec![])]));
	let (List, _) = read_detailed(&Be, &AppKey::from_aumid("Vendor.Both"), 10, Duration::from_secs(10));
	assert_eq!(List.which, Which::Both);

}

#[test]
fn a_shell_that_hangs_costs_the_budget_and_not_much_more_and_nothing_else_is_queued_behind_it() {

	let Id = "Vendor.Hang";
	let mut Be = Fake::new(&["C:\\x.txt", "C:\\y.txt"]);
	Be.hang_links = true;
	Be.put(appid::AUTOMATIC_EXT, Id, automatic_file(3, &[(e(1, Some(0), 5, "C:\\x.txt"), Some(doc("C:\\x.txt"))), (e(2, None, 9, "C:\\y.txt"), Some(doc("C:\\y.txt")))]));
	Be.put(appid::CUSTOM_EXT, Id, custom_file(&[(CategoryKind::Tasks, vec![L { target: Some("C:\\x.txt".into()), ..Default::default() }])]));
	let Budget = Duration::from_millis(150);
	let T = std::time::Instant::now();
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Budget);
	let Took = T.elapsed();
	assert!(Rep.out_of_time);
	assert!(Took >= Budget && Took < Budget + Duration::from_millis(500), "took {Took:?}");
	let Calls = Be.links_calls.borrow();
	assert_eq!(Calls.len(), 1, "the one call for the custom links and the pins; the stand-in for Recent is not tried with no time left: {Calls:?}");
	assert!(Calls[0].0 <= Budget, "the shell was given what was left of the budget, not more: {:?}", Calls[0].0);
	assert!(Be.asked.borrow().is_empty(), "the shell's own lists are not asked after the budget is spent");
	assert_eq!(List.pinned.len(), 1);

}

#[test]
fn the_links_handed_to_the_shell_thread_are_capped_over_all_the_categories() {

	let Id = "Vendor.Many";
	let mut Be = Fake::new(&[]);
	Be.put(appid::AUTOMATIC_EXT, Id, automatic_file(3, &[]));
	let Cats: Vec<(CategoryKind, Vec<L>)> =
		(0..20).map(|c| (CategoryKind::Named(format!("Category {c}")), (0..25).map(|K| L { target: Some(format!("C:\\Apps\\app{c}_{K}.exe")), ..Default::default() }).collect())).collect();
	Be.put(appid::CUSTOM_EXT, Id, custom_file(&Cats));
	let _ = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(20));
	let Calls = Be.links_calls.borrow();
	assert_eq!(Calls.first().map(|c| c.1), Some(MAX_CUSTOM_LINKS), "{Calls:?}");

}

#[test]
fn a_file_caught_in_the_middle_of_a_rewrite_is_read_once_more() {

	let Id = "Vendor.Torn";
	let mut Be = Fake::new(&["C:\\x.txt", "C:\\t.txt"]);
	Be.put(appid::AUTOMATIC_EXT, Id, automatic_file(3, &[(e(1, Some(0), 5, "C:\\x.txt"), Some(doc("C:\\x.txt")))]));
	Be.put(appid::CUSTOM_EXT, Id, custom_file(&[(CategoryKind::Tasks, vec![L { target: Some("C:\\t.txt".into()), title: Some("Task".into()), ..Default::default() }])]));
	for Ext in [appid::AUTOMATIC_EXT, appid::CUSTOM_EXT] {
		Be.torn_once.borrow_mut().insert((Ext.to_string(), appid::file_stem(appid::app_id(Id))));
	}
	let (List, Rep) = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(10));
	assert_eq!(List.pinned.len(), 1, "the pin of the second read of the automatic file");
	assert_eq!(List.tasks.len(), 1, "the task of the second read of the custom file");
	assert_eq!((Rep.destlist_version, Rep.custom_complete), (Some(3), Some(true)));
	assert_eq!(*Be.file_reads.borrow(), 2 + 2, "two files asked for, each once more");
	let mut Be = Fake::new(&[]);
	Be.put(appid::AUTOMATIC_EXT, Id, automatic_file(3, &[]));
	let _ = read_detailed(&Be, &AppKey::from_aumid(Id), 10, Duration::from_secs(10));
	assert_eq!(*Be.file_reads.borrow(), 2, "the pair of reads that found the file, and no more");

}

#[test]
fn the_dock_s_lower_case_key_gives_way_to_the_launch_path_with_the_program_s_own_spelling() {

	let App = |Key: &str, Launch: Option<Launch>| DockApp { key: Key.into(), name: String::new(), pinned: false, launch: Launch, icon: IconSource::Window(0), windows: vec![], active: false };
	let real = "C:\\Users\\\u{130}brahim\\AppData\\Local\\Programs\\app\\app.exe";
	let Key = real.to_lowercase();
	assert_ne!(Key, real.to_ascii_lowercase(), "the lower-cased spelling is not the one the hash was made of");
	let WithLaunch = AppKey::from_dock_app(&App(&Key, Some(Launch::Exe { path: real.into(), args: String::new() })));
	assert_eq!(WithLaunch.exe.as_deref(), Some(Path::new(real)));
	let Other = AppKey::from_dock_app(&App(r"c:\a\a.exe", Some(Launch::Exe { path: r"C:\b\b.exe".into(), args: String::new() })));
	assert_eq!(Other.exe.as_deref(), Some(Path::new(r"c:\a\a.exe")));

}
