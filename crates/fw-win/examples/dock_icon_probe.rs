use std::collections::BTreeMap;

use fw_win::dock::iconload::{self, Used};
use fw_win::dock::iconpick;
use fw_win::dock::magnify::MAX_PEAK;
use fw_win::dock::model::{self, DockApp, DockItem};
use fw_win::dock::pins::{self, RealDisk};
use fw_win::dock::{IconSource, identity};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Before {
	PackageViaShell,
	ProgramViaShell,
	ResourceViaShell,
	OtherViaShell,
	WindowIcon,
}

fn is_program(P: &std::path::Path) -> bool {
	P.extension().is_some_and(|E| ["exe", "dll", "scr", "cpl", "ocx"].iter().any(|X| E.eq_ignore_ascii_case(X)))
}

fn before(App: &DockApp) -> (Before, Option<u32>) {

	let Chain = App.icon_chain();
	match &Chain[0] {
		IconSource::Packaged(_) => (Before::PackageViaShell, None),
		IconSource::File(P) if is_program(P) => (Before::ProgramViaShell, iconload::program_frames(P, 0).and_then(|F| F.iter().map(|F| F.side()).max())),
		IconSource::Resource { file: File, index: Index } if is_program(File) => (Before::ResourceViaShell, iconload::program_frames(File, *Index).and_then(|F| F.iter().map(|F| F.side()).max())),
		IconSource::Window(_) => (Before::WindowIcon, iconload::fetch_without_shell(&Chain[0], 32).map(|(_, Side)| Side)),
		_ => (Before::OtherViaShell, None),
	}

}

fn after(App: &DockApp, Need: u32) -> (Option<Used>, Option<u32>) {

	let Chain = App.icon_chain();
	for I in iconload::order(&Chain) {
		if let Some((Used, Side)) = iconload::fetch_without_shell(&Chain[I], Need) {
			return (Some(Used), Some(Side));
		}
		if !matches!(Chain[I], IconSource::Window(_)) {
			return (None, None);
		}
	}
	(None, None)

}

fn main() {

	let Args: Vec<String> = std::env::args().collect();
	let Units: Vec<f32> = Args
		.iter()
		.position(|a| a == "--units")
		.and_then(|I| Args.get(I + 1))
		.map(|V| V.split(',').filter_map(|S| S.trim().parse().ok()).collect())
		.unwrap_or_else(|| vec![1.0, 1.25, 1.5, 2.0]);

	let PinsShown: Vec<_> = pins::inspect_pins(&RealDisk).iter().filter_map(|R| R.app.clone()).collect();
	let Items = model::merge(&PinsShown, identity::running_groups(), 0);
	let Apps: Vec<DockApp> = Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a.clone()) } else { None }).collect();
	let Running = Apps.iter().filter(|a| a.running()).count();
	println!("apps in the dock: {} ({} pinned, {} running, {} both); places: 2", Apps.len(), Apps.iter().filter(|a| a.pinned).count(), Running, Apps.iter().filter(|a| a.pinned && a.running()).count());
	let ByKind = |F: &dyn Fn(&IconSource) -> bool| Apps.iter().filter(|a| F(&a.icon)).count();
	println!(
		"the app's own icon is: a package {}, a program file {}, a shortcut's icon location {}, a window only {}",
		ByKind(&|S| matches!(S, IconSource::Packaged(_))),
		ByKind(&|S| matches!(S, IconSource::File(_))),
		ByKind(&|S| matches!(S, IconSource::Resource { .. })),
		ByKind(&|S| matches!(S, IconSource::Window(_)))
	);

	let Packaged: Vec<String> = Apps.iter().flat_map(|a| a.icon_chain()).filter_map(|S| if let IconSource::Packaged(Id) = S { Some(Id) } else { None }).collect();
	let mut Readable = 0;
	let (mut WithUnplated, mut BiggestUnplated256) = (0, 0);
	for Id in &Packaged {
		if let Some(Found) = iconload::package_assets(Id) {
			Readable += 1;
			let Unplated: Vec<_> = Found.files.iter().filter(|(_, V)| V.unplated).collect();
			WithUnplated += (!Unplated.is_empty()) as usize;
			BiggestUnplated256 += Unplated.iter().any(|(_, V)| V.px >= 256) as usize;
		}
	}
	println!("packaged apps: {}; their manifest and logo folder could be read: {}; of those with unplated files: {} (up to 256 px: {})", Packaged.len(), Readable, WithUnplated, BiggestUnplated256);

	let mut FramesHist: BTreeMap<u32, usize> = BTreeMap::new();
	let mut UnreadablePrograms = 0;
	for a in &Apps {
		let (File, Index) = match &a.icon {
			IconSource::File(P) if is_program(P) => (P.clone(), 0),
			IconSource::Resource { file: File, index: Index } if is_program(File) => (File.clone(), *Index),
			_ => continue,
		};
		match iconload::program_frames(&File, Index).and_then(|F| F.iter().map(|F| F.side()).max()) {
			Some(Side) => *FramesHist.entry(Side).or_default() += 1,
			None => UnreadablePrograms += 1,
		}
	}
	println!("programs: largest icon frame (px: count) {:?}, no icon group readable: {}", FramesHist, UnreadablePrograms);

	for &Unit in &Units {
		let (Rest, Need) = (iconpick::rest_px(Unit), iconpick::peak_px(Unit, MAX_PEAK));
		let Sizes = iconpick::level_sizes(Rest, Need);
		let PerIcon: usize = Sizes.iter().map(|S| (S * S * 4) as usize).sum();
		println!("\n== unit {Unit}: rest {Rest} px, needed at the peak {Need} px, kept sizes {Sizes:?} = {} KB per icon ({} KB for {} icons + 2 places)", PerIcon / 1024, PerIcon * (Apps.len() + 2) / 1024, Apps.len());
		let (mut BKinds, mut AKinds): (BTreeMap<Before, usize>, BTreeMap<String, usize>) = (BTreeMap::new(), BTreeMap::new());
		let (mut BSmall, mut BKnown, mut ASmall, mut AKnown) = (0, 0, 0, 0);
		for App in &Apps {
			let (Kind, Native) = before(App);
			*BKinds.entry(Kind).or_default() += 1;
			if let Some(N) = Native {
				BKnown += 1;
				BSmall += (N < Need) as usize;
			}
			let (Used, Native) = after(App, Need);
			*AKinds.entry(Used.map_or("shell".to_string(), |U| format!("{U:?}"))).or_default() += 1;
			if let Some(N) = Native {
				AKnown += 1;
				ASmall += (N < Need) as usize;
			}
		}
		println!("  before, by what the first source was: {BKinds:?}");
		println!("  before, detail known for {BKnown}, of those smaller than {Need} px: {BSmall}");
		println!("  after,  by what the picture comes from: {AKinds:?}");
		println!("  after,  detail known for {AKnown}, of those smaller than {Need} px: {ASmall}");

		let T = std::time::Instant::now();
		let (mut Done, mut Slowest) = (0, std::time::Duration::ZERO);
		for App in &Apps {
			let Chain = App.icon_chain();
			if after(App, Need).0.is_none() {
				continue;
			}
			let One = std::time::Instant::now();
			if iconload::load_levels(&Chain, &Sizes).is_ok() {
				Done += 1;
				Slowest = Slowest.max(One.elapsed());
			}
		}
		println!("  loading {Done} icons (all sizes made): {:?} in all, {:?} for the slowest", T.elapsed(), Slowest);
	}

}
