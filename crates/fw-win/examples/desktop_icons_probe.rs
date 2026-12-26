use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use fw_core::desktop::items::Visibility;
use fw_core::desktop::virtuals::{self, Choices, IconChoice, VirtualKind, Why};
use fw_win::desktop::items::{ChosenVirtuals, DesktopItems, PathFolders, SystemVirtuals, VirtualSource};
use fw_win::desktop::registry::SystemRegistry;

fn main() {

	fw_win::shell::ensure_com();
	let Reg = SystemRegistry;
	let Windows = virtuals::read(&Reg);
	println!("== WINDOWS' OWN SETTING (read-only)");
	for (K, Why) in &Windows.kinds {
		let How = match Why {
			Why::Set(_) => "by a value",
			Why::Default(_) => "by the default",
		};
		println!("  {:<12} shown={} ({How})", K.english_name(), Why.shown());
	}
	println!("  show desktop icons: {}   policy NoDesktop: {}", Windows.show_icons, Windows.policy_no_desktop);

	println!("\n== WHAT EACH CHOICE MAKES OF IT");
	for Choice in [IconChoice::Follow, IconChoice::Show, IconChoice::Hide] {
		let mut C = Choices::default();
		for K in VirtualKind::ALL {
			C.set(K, Choice);
		}
		let s = virtuals::apply(Windows.clone(), &C);
		println!("  all {Choice:?}: shown = {:?}", s.shown().iter().map(|K| K.english_name()).collect::<Vec<_>>());
	}
	let Master = |M: IconChoice| virtuals::apply(Windows.clone(), &Choices { show_icons: M, ..Default::default() }).desktop_disabled();
	println!("  desktop disabled with show-icons follow / show / hide: {} / {} / {}", Master(IconChoice::Follow), Master(IconChoice::Show), Master(IconChoice::Hide));

	println!("\n== THE SHELL'S NAMES, AND WHETHER IT CAN LIST EACH AS A FOLDER");
	for K in VirtualKind::ALL {
		let Name = fw_win::shellfolder::display_name(&K.parsing_name());
		let Place = fw_win::shellfolder::browsable(&K.parsing_name());
		println!(
			"  {:<12} shell name has {:?} characters   browsable by us: {}   (it is a folder on disk: {})",
			K.english_name(),
			Name.as_ref().map(|N| N.chars().count()),
			Place.is_some(),
			Place.as_ref().is_some_and(|p| p.fs_path.is_some())
		);
	}
	println!("  the user's folder is found: {}", fw_win::desktop::items::profile_dir().is_some_and(|p| p.is_dir()));

	println!("\n== THE RECYCLE BIN (counts only)");
	match fw_win::recycle::info() {
		Ok((N, _bytes)) => println!("  items: {N}  full: {}", N > 0),
		Err(E) => println!("  not read: {E:#}"),
	}
	println!("  bin folders of this user the watch would observe: {}", fw_win::desktop::binwatch::existing_bin_dirs().len());

	println!("\n== END TO END: the item source with the choices applied, over empty scratch folders");
	let Dir = std::env::temp_dir().join(format!("fw-icons-probe-{}", std::process::id()));
	let _ = std::fs::create_dir_all(&Dir);
	let Mode = Arc::new(AtomicU8::new(0));
	let M2 = Mode.clone();
	let Choices: Arc<dyn Fn() -> Choices + Send + Sync> = Arc::new(move || {
		let mut C = Choices::default();
		match M2.load(Ordering::SeqCst) {
			1 => {
				VirtualKind::ALL.iter().for_each(|K| C.set(*K, IconChoice::Show));
				C.show_icons = IconChoice::Show;
			}
			2 => {
				VirtualKind::ALL.iter().for_each(|K| C.set(*K, IconChoice::Hide));
				C.show_icons = IconChoice::Show;
			}
			3 => C.show_icons = IconChoice::Hide,
			4 => C.show_icons = IconChoice::Show,
			_ => {}
		}
		C
	});
	let Inner: Arc<dyn VirtualSource> = Arc::new(SystemVirtuals::new(Arc::new(SystemRegistry)));
	let Source = Arc::new(ChosenVirtuals { inner: Inner, choices: Choices });
	let Items = DesktopItems::start(Arc::new(PathFolders { user: Some(Dir.clone()), public: None }), Source, Visibility::default(), false, |_| {});
	Items.watch_recycle_bin();
	for (Label, M) in [("follow", 0u8), ("show all", 1), ("hide all", 2), ("master switch hidden", 3), ("master switch shown", 4), ("follow again", 0)] {
		Mode.store(M, Ordering::SeqCst);
		Items.refresh_virtuals();
		let Shown = Items.items();
		let Bin = Shown.iter().find(|I| matches!(I.origin, fw_core::desktop::items::Origin::Virtual(VirtualKind::RecycleBin)));
		println!("  {Label:<22} items: {}   bin picture state: {:?}", Shown.len(), Bin.map(|b| b.recycle_full));
	}
	drop(Items);
	let _ = std::fs::remove_dir_all(&Dir);
	println!("\nDone. Nothing was written.");

}
