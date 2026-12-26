use std::sync::Arc;
use std::time::Instant;

use fw_core::desktop::grid::{Grid, IconSize, metrics};
use fw_core::desktop::import::{Assumption, ImportFailure, coordinate_range, convert, diagnose};
use fw_core::desktop::items::{DesktopModel, FolderOrigin, ItemId, Origin, Visibility, VirtualState, sort_items};
use fw_core::desktop::layout::MonitorSpec;
use fw_core::desktop::placement::{TileAnchor, plan};
use fw_core::desktop::registry::{Hive, RegRead};
use fw_core::desktop::store::Store;
use fw_core::desktop::virtuals::{self, VirtualKind, Why};
use fw_core::desktop::wallpaper::{Source, is_transcoded_copy};
use fw_core::desktop::{Rect, Size};
use fw_core::{SortDir, SortKey};
use fw_win::desktop::items::{Folders, SystemFolders, public_desktop_dir, user_desktop_dir};
use fw_win::desktop::registry::SystemRegistry;
use fw_win::desktop::render::{Decoder, ImageDecoder, RenderOptions, render_all};
use fw_win::desktop::wallpaper::{DiskStamper, current, file_type};
use fw_win::desktop::{import, monitors};

fn r(X: &Rect) -> String {
	format!("({}, {}, {}, {})", X.left, X.top, X.right, X.bottom)
}

fn main() {

	let Render = std::env::args().any(|A| A == "--render");
	let Aware = monitors::make_process_per_monitor_aware();
	let Ms = monitors::list();
	println!("== MONITORS: {} (per-monitor aware set by this probe: {Aware})", Ms.len());
	for (I, M) in Ms.iter().enumerate() {
		println!(
			"  #{I}{} rect={} {}x{} work={} scale={}% dpi={} device-key-is-interface-path={}",
			if M.primary { " primary" } else { "" },
			r(&M.rect),
			M.rect.width(),
			M.rect.height(),
			r(&M.work),
			M.scale_percent,
			M.dpi,
			M.device_key.starts_with(r"\\?\DISPLAY#")
		);
	}
	let Specs: Vec<MonitorSpec> = Ms.iter().map(|M| M.spec()).collect();

	let Reg: Arc<SystemRegistry> = Arc::new(SystemRegistry);
	let T = Instant::now();
	let Wp = current(Reg.clone(), &monitors::device_rects(&Ms));
	println!("\n== WALLPAPER (read in {:?})", T.elapsed());
	println!("  source: {}", if Wp.source == Source::DesktopWallpaperCom { "IDesktopWallpaper (COM)" } else { "registry fallback (COM gave nothing)" });
	println!("  position mode: {}{}", Wp.position.name(), if Wp.position_assumed { " (ASSUMED: unknown style number)" } else { "" });
	println!("  kind: {:?}  background colour: {:?}  slideshow: {:?}", Wp.kind, Wp.background, Wp.slideshow);
	println!("  per-virtual-desktop values: {} desktops, current has its own picture: {}", Wp.per_desktop.len(), Wp.per_desktop.iter().any(|d| d.current && d.picture.is_some()));
	let Pictures = Wp.pictures();
	for (I, M) in Wp.monitors.iter().enumerate() {
		let SameKey = Ms.iter().find(|X| X.rect == M.rect).map(|X| X.device_key == M.device);
		let (Ty, Dims) = match &Pictures[I] {
			Some(P) => (file_type(P).unwrap_or("not a picture type we know"), fw_win::look::decode::dimensions(P)),
			None => ("(no picture: colour)", None),
		};
		let Transcoded = Pictures[I].as_deref().is_some_and(is_transcoded_copy);
		println!(
			"  monitor {I}: rect={} file type={Ty} transcoded-copy={Transcoded} pixels={:?} (COM device path equals our key: {})",
			r(&M.rect),
			Dims,
			if Wp.source == Source::DesktopWallpaperCom { format!("{SameKey:?}") } else { "n/a".into() }
		);
	}
	let Rects: Vec<Rect> = Wp.monitors.iter().map(|M| M.rect).collect();
	let Vs = fw_core::desktop::geom::virtual_screen(&Rects);
	if let Some((W, H)) = Pictures.iter().flatten().next().and_then(|P| fw_win::look::decode::dimensions(P)) {
		println!("  placement of a {W} x {H} picture ({}):", Wp.position.name());
		for (I, M) in Wp.monitors.iter().enumerate() {
			let P = plan(Wp.position, Size::new(W, H), M.rect, Vs, TileAnchor::VirtualScreen);
			println!("    monitor {I}: use {} of the picture -> draw at {} in a {}x{} bitmap, {} bar(s), tile origin {:?}", r(&P.src), r(&P.dst), P.target.w, P.target.h, P.bars.len(), P.tile);
		}
	}
	if Render {
		match Pictures.iter().flatten().next() {
			Some(P) => {
				let T = Instant::now();
				let Dec = ImageDecoder.decode(P);
				println!("  decode of the first picture: {:?} -> {}", T.elapsed(), Dec.as_ref().map(|B| format!("{}x{}", B.width, B.height)).unwrap_or_else(|E| format!("failed: {E:#}")));
				drop(Dec);
				let T = Instant::now();
				let Out = render_all(&Wp, &RenderOptions { anchor: TileAnchor::VirtualScreen, cache: None }, &ImageDecoder, &DiskStamper);
				println!("  decode + one bitmap per monitor, no cache: {:?} -> {}", T.elapsed(), Out.iter().map(|B| format!("{}x{}{}", B.bitmap.width, B.bitmap.height, B.note.as_ref().map(|n| format!(" [{n}]")).unwrap_or_default())).collect::<Vec<_>>().join(", "));
			}
			None => println!("  --render: no picture to decode"),
		}
	}

	println!("\n== DESKTOP ITEMS");
	let (UserDir, PublicDir) = (user_desktop_dir(), public_desktop_dir());
	println!(
		"  known folders: user found={} public found={} different={} user redirected to a cloud folder={}",
		UserDir.is_some(),
		PublicDir.is_some(),
		UserDir != PublicDir,
		UserDir.as_ref().is_some_and(|P| P.to_string_lossy().to_lowercase().contains("onedrive"))
	);
	let folders = SystemFolders::new();
	let mut Model = DesktopModel::new(Visibility::default());
	for O in [FolderOrigin::User, FolderOrigin::Public] {
		match folders.list(O) {
			Ok(Files) => {
				let Hidden = Files.iter().filter(|F| F.attrs & 2 != 0).count();
				let System = Files.iter().filter(|F| F.attrs & 4 != 0).count();
				let Dirs = Files.iter().filter(|F| F.is_dir).count();
				let Cloud = Files.iter().filter(|F| F.attrs & (0x1000 | 0x40000 | 0x400000) != 0).count();
				println!("  {O:?}: {} entries ({Dirs} folders, {Hidden} hidden, {System} system, {Cloud} online-only placeholders)", Files.len());
				Model.set_files(O, Files);
			}
			Err(E) => println!("  {O:?}: could not list ({E})"),
		}
	}
	let Vset = virtuals::read(Reg.as_ref());
	println!("  virtual items enabled: {}", if Vset.shown().is_empty() { "none".to_string() } else { Vset.shown().iter().map(|k| format!("{} ({})", k.english_name(), if matches!(Vset.kinds.iter().find(|(kk, _)| kk == k).unwrap().1, Why::Set(_)) { "set by the user" } else { "default" })).collect::<Vec<_>>().join(", ") });
	println!("  not shown: {}", VirtualKind::ALL.iter().filter(|k| !Vset.is_shown(**k)).map(|k| k.english_name()).collect::<Vec<_>>().join(", "));
	println!("  show-desktop-icons switch: {}  NoDesktop policy: {}", Vset.show_icons, Vset.policy_no_desktop);
	println!("  Explorer's show-hidden / super-hidden: Hidden={:?} ShowSuperHidden={:?}", Reg.dword(Hive::CurrentUser, virtuals::KEY_ADVANCED, "Hidden"), Reg.dword(Hive::CurrentUser, virtuals::KEY_ADVANCED, "ShowSuperHidden"));
	let RecycleFull = fw_win::sta::call(std::time::Duration::from_secs(5), || fw_win::recycle::info().map(|(n, _)| n > 0).unwrap_or(false)).unwrap_or(false);
	println!("  Recycle Bin has items: {RecycleFull}");
	let Vstate = VirtualState { shown: Vset.shown(), recycle_full: RecycleFull, disabled: Vset.desktop_disabled() };
	Model.set_virtuals(Vstate);
	let Count = |M: &DesktopModel| {
		let It = M.items();
		let By = |F: fn(&Origin) -> bool| It.iter().filter(|I| F(&I.origin)).count();
		(It.len(), By(|O| matches!(O, Origin::Virtual(_))), By(|O| matches!(O, Origin::User)), By(|O| matches!(O, Origin::Public)), It.iter().filter(|I| I.same_name_elsewhere).count())
	};
	let C = Count(&Model);
	println!("  merged, hidden and system files hidden: {} items = {} virtual + {} user + {} public; names in both folders (items): {}", C.0, C.1, C.2, C.3, C.4);
	Model.set_visibility(Visibility { show_hidden: true, show_system: true, ..Default::default() });
	let C2 = Count(&Model);
	println!("  merged, show hidden + system on:        {} items = {} virtual + {} user + {} public", C2.0, C2.1, C2.2, C2.3);
	Model.set_visibility(Visibility::default());
	let ShellCount = fw_win::sta::call(std::time::Duration::from_secs(10), || {
		for Name in ["shell:::{00021400-0000-0000-C000-000000000046}", "shell:Desktop", "::{00021400-0000-0000-C000-000000000046}"] {
			let mut n = 0usize;
			if fw_win::shellfolder::list(Name, &|| false, &mut |B| n += B.len()).is_ok() {
				return Some((n, Name));
			}
		}
		None
	})
	.flatten();
	println!(
		"  the shell's own enumeration of the Desktop folder object: {}",
		ShellCount.map(|(n, via)| format!("{n} items (asked as \"{via}\"; hidden ones only if Explorer's setting shows them)")).unwrap_or_else(|| "not available".into())
	);

	println!("\n== LAYOUT (dry run, in memory)");
	let mut Items = Model.items();
	sort_items(&mut Items, SortKey::Name, SortDir::Asc);
	let Ids: Vec<ItemId> = Items.iter().map(|I| I.id.clone()).collect();
	let mut store = Store::default();
	for s in &Specs {
		let G = Grid::new(s.work, metrics(IconSize::Medium, s.scale_percent));
		println!("  grid of {}: {} x {} cells of {} px (medium icons at {}%)", r(&s.rect), G.cols, G.rows, G.metrics.pitch_x, s.scale_percent);
	}
	let Res = store.resolve(&Specs, fw_core::desktop::layout::Listing::complete(&Ids), 0);
	let Per: Vec<usize> = (0..Specs.len()).map(|I| Res.placed.values().filter(|P| P.monitor == I).count()).collect();
	println!("  {} items -> placed {} (per monitor {Per:?}), unplaced {}, fresh {}", Ids.len(), Res.placed.len(), Res.unplaced.len(), Res.fresh.len());

	println!("\n== IMPORT OF EXPLORER'S ICON POSITIONS (IFolderView::GetItemPosition, read-only)");
	let T = Instant::now();
	match import::read_explorer_positions(UserDir.clone(), PublicDir.clone()) {
		Ok(Ep) => {
			println!("  worked in {:?}: {} items in Explorer's view, {} positions read and named, {} not ours (profile folder, OneDrive, libraries ...)", T.elapsed(), Ep.total, Ep.positions.len(), Ep.unmapped);
			let Ours: std::collections::BTreeSet<ItemId> = Model.items().into_iter().map(|I| I.id).collect();
			let Theirs: std::collections::BTreeSet<ItemId> = Ep.positions.iter().map(|P| P.id.clone()).collect();
			println!(
				"  our item list against Explorer's view: {} in both, {} only in ours, {} only in Explorer's (the default show-hidden rules)",
				Ours.intersection(&Theirs).count(),
				Ours.difference(&Theirs).count(),
				Theirs.difference(&Ours).count()
			);
			println!("  the view's own spacing (GetSpacing): {:?}, icon size: {:?}; pitch seen in the positions (most common step across, down): {:?}", Ep.spacing, Ep.icon_px, fw_core::desktop::import::observed_pitch(&Ep.positions));
			if let Some(((X0, X1), (Y0, Y1))) = coordinate_range(&Ep.positions) {
				println!("  coordinates as returned: x {X0} .. {X1}, y {Y0} .. {Y1} (virtual screen {} x {}, origin {}, {})", Vs.width(), Vs.height(), Vs.left, Vs.top);
			}
			println!("  how many land on a monitor's grid if the numbers are in units of N % pixels: {:?}", diagnose(&Ep.positions, &Specs, IconSize::Medium));
			match convert(&Ep.positions, &Specs, IconSize::Medium, Assumption::default()) {
				Ok(C) => println!("  at face value (physical pixels, origin = virtual screen's top-left): accepted, {} of {} fit", C.fit, C.total),
				Err(ImportFailure::UnitsDoubtful { fit: Fit, total: Total }) => println!("  at face value: REFUSED, only {Fit} of {Total} fit (the units are not what the importer assumes: shell plan test T13)"),
				Err(E) => println!("  at face value: {E}"),
			}
		}
		Err(E) => println!("  could not import: {E} (after {:?})", T.elapsed()),
	}

}
