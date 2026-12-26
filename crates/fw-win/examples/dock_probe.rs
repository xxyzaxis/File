use std::path::Path;

use fw_win::dock::identity;
use fw_win::dock::model::{self, DockItem};
use fw_win::dock::pins::{self, Fate, RealDisk};

fn name_of(P: &Path) -> String {
	P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default()
}

fn main() {

	let Reports = pins::inspect_pins(&RealDisk);
	println!("== PINS (the taskbar's order)");
	for R in &Reports {
		let (Target, Aumid, Icon) = match &R.facts {
			Some(F) => (name_of(&F.target), F.aumid.clone(), if F.icon_file.is_empty() { "-".into() } else { name_of(Path::new(&F.icon_file)) }),
			None => ("(package, no shortcut)".into(), Some(R.file.clone()), "-".into()),
		};
		let Fate = match &R.fate {
			Fate::Alive => "alive".to_string(),
			Fate::Moved(P) => format!("MOVED -> {}", P.display()),
			Fate::Dead(Why) => format!("DEAD ({Why:?}), left out"),
		};
		println!("  {:<30} program={Target:<16} aumid={:<60} icon={Icon:<18} {Fate}", R.file, Aumid.as_deref().unwrap_or("-"));
	}
	let PinsShown: Vec<_> = Reports.iter().filter_map(|R| R.app.clone()).collect();

	println!("\n== RUNNING GROUPS (before: the window's own id; after: with the process's package id)");
	let Tasks = fw_win::tasklist::tasks();
	for (_, Ts) in fw_win::tasklist::grouped(Tasks) {
		let T = &Ts[0];
		println!(
			"  before: {:<28} window id={:<12} process package id={}",
			T.exe.as_deref().map(name_of).unwrap_or_default(),
			T.app_id.as_deref().unwrap_or("-"),
			identity::process_aumid(T.pid).as_deref().unwrap_or("-")
		);
	}
	let Groups = identity::running_groups();
	println!("\n== THE DOCK'S MIDDLE ISLAND (pins merged with the groups)");
	let Items = model::merge(&PinsShown, Groups, fw_win::dock::foreground_root());
	for It in &Items {
		if let DockItem::App(a) = It {
			println!("  {:<30} {:<7} {:<8} windows={} icon={}", a.name, if a.pinned { "pinned" } else { "running" }, if a.running() { "running" } else { "idle" }, a.windows.len(), match &a.icon {
				fw_win::dock::IconSource::Packaged(_) => "package logo".to_string(),
				fw_win::dock::IconSource::File(P) => format!("file {}", name_of(P)),
				fw_win::dock::IconSource::Resource { file: File, index: Index } => format!("resource {}#{Index}", name_of(File)),
				Other => format!("{Other:?}"),
			});
		}
	}

	if std::env::args().any(|a| a == "--icons") {
		let Parallel = std::env::args().any(|a| a == "--parallel");
		println!("
== ICONS (each source of the chain, 64 px{})", if Parallel { ", all apps at once" } else { "" });
		let Apps: Vec<_> = Items.iter().filter_map(|It| if let DockItem::App(a) = It { Some(a.clone()) } else { None }).collect();
		let One = |a: &fw_win::dock::DockApp| {
			let mut Out = format!("  {}
", a.name);
			{
				for Src in a.icon_chain() {
					let What = match &Src {
						fw_win::dock::IconSource::Packaged(Id) => format!("package {Id}"),
						fw_win::dock::IconSource::File(P) => format!("file {}", name_of(P)),
						fw_win::dock::IconSource::Resource { file: File, index: Index } => format!("resource {}#{Index}", name_of(File)),
						fw_win::dock::IconSource::Window(_) => "window icon".to_string(),
						Other => format!("{Other:?}"),
					};
					match fw_win::dock::icons::icon_bgra(&Src, 64) {
						Ok(B) => {
							let Px = B.data.chunks_exact(4);
							let N = Px.len().max(1) as f32;
							let Opaque = B.data.chunks_exact(4).filter(|P| P[3] > 16).count() as f32 / N;
							let White = B.data.chunks_exact(4).filter(|P| P[3] > 200 && P[0] > 235 && P[1] > 235 && P[2] > 235).count() as f32 / N;
							Out += &format!("      {What:<70} ok {}x{} opaque {:.0} % near-white {:.0} %
", B.width, B.height, Opaque * 100.0, White * 100.0);
						}
						Err(E) => Out += &format!("      {What:<70} FAILED: {E:#}
"),
					}
				}
			}
			Out
		};
		if Parallel {
			let Outs: Vec<String> = std::thread::scope(|s| {
				let Hs: Vec<_> = Apps.iter().map(|a| s.spawn(|| One(a))).collect();
				Hs.into_iter().map(|H| H.join().unwrap_or_default()).collect()
			});
			Outs.iter().for_each(|O| print!("{O}"));
		} else {
			Apps.iter().for_each(|a| print!("{}", One(a)));
		}
	}

}
