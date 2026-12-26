use std::collections::HashSet;
use std::time::Instant;

use fw_win::dock::identity;
use fw_win::dock::pins;
use fw_win::jumplists::appid::{self, Form};
use fw_win::jumplists::{self, AppKey, Real};

fn count_files(Dir: &std::path::Path) -> usize {
	std::fs::read_dir(Dir).map(|R| R.flatten().count()).unwrap_or(0)
}

type Snapshot = std::collections::HashMap<String, (u64, Option<std::time::SystemTime>)>;

fn snapshot(Dir: &std::path::Path) -> Snapshot {

	let mut M = Snapshot::new();
	if let Ok(Rd) = std::fs::read_dir(Dir) {
		for E in Rd.flatten() {
			if let Ok(Md) = E.metadata() {
				M.insert(E.file_name().to_string_lossy().to_lowercase(), (Md.len(), Md.modified().ok()));
			}
		}
	}
	M

}

fn differences(a: &Snapshot, B: &Snapshot, Asked: &HashSet<String>) -> [(usize, usize); 3] {

	let StemAsked = |N: &str| N.split('.').next().is_some_and(|S| Asked.contains(S));
	let mut Out = [(0, 0); 3];
	let mut Bump = |I: usize, Name: &str| {
		if StemAsked(Name) { Out[I].0 += 1 } else { Out[I].1 += 1 }
	};
	for (N, V) in B {
		match a.get(N) {
			Some(Old) if Old != V => Bump(0, N),
			None => Bump(1, N),
			_ => {}
		}
	}
	for N in a.keys() {
		if !B.contains_key(N) {
			Bump(2, N);
		}
	}
	Out

}

fn main() {

	let mut Asked: HashSet<String> = HashSet::new();
	let Some(Root) = appid::recent_root() else {
		println!("APPDATA is not set");
		return;
	};
	let (AutoDir, CustomDir) = (Root.join("AutomaticDestinations"), Root.join("CustomDestinations"));
	let Before = (count_files(&AutoDir), count_files(&CustomDir));
	let Auto = appid::stems_in(&AutoDir, appid::AUTOMATIC_EXT);
	let Custom = appid::stems_in(&CustomDir, appid::CUSTOM_EXT);
	println!("== FILES: {} automatic, {} custom", Before.0, Before.1);

	let T = Instant::now();
	let Apps = fw_win::apps::list().unwrap_or_default();
	println!("\n== 1. APPID HASH, settled against {} apps of 'All apps' (listed in {:?})", Apps.len(), T.elapsed());
	let Ids: Vec<String> = Apps.iter().map(|a| a.id.clone()).collect();
	let T = Instant::now();
	let Rows = appid::sweep(&Ids, &Auto, &Custom);
	println!("sweep: {} parameter-and-text combinations in {:?}", Rows.len(), T.elapsed());
	println!("{:<4} {:<11} {:<18} {:<18} {:<8} {:<10} {:<10} {:>6} {:>6}", "rank", "polynomial", "init", "xor-out", "reflect", "text", "", "auto", "custom");
	for (I, R) in Rows.iter().take(4).enumerate() {
		let P = R.params;
		println!(
			"{:<4} {:<11} {:016x}   {:016x}   in={:<5} out={:<5} {:?} {:>6} {:>6}",
			I + 1,
			format!("{:?}", P.poly),
			P.init,
			P.xor_out,
			P.reflect_in,
			P.reflect_out,
			R.text,
			R.in_first,
			R.in_second
		);
	}
	let WithHits = Rows.iter().filter(|R| R.in_first + R.in_second > 0).count();
	println!("combinations that name at least one file: {WithHits} of {} (the settled one is rank 1: {})", Rows.len(), Rows[0].params == appid::SETTLED && Rows[0].text == appid::TextForm::UpperUtf16);
	println!("note: a second row with the same parameters and text AS WRITTEN counts only the identities that are already upper case");

	let Folders = appid::known_folders_now();
	let T = Instant::now();
	let mut ByForm: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
	let (mut AppsAuto, mut AppsCustom) = (0usize, 0usize);
	for a in &Apps {
		let Exe = fw_win::dock::startapps::location(a).filter(|P| P.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")));
		let Cands = appid::candidates(Some(&a.id), Exe.as_deref(), &Folders);
		let (mut Ha, mut Hc) = (false, false);
		for C in &Cands {
			let S = appid::file_stem(C.id);
			let (Ia, Ic) = (Auto.contains(&S), Custom.contains(&S));
			if Ia || Ic {
				let E = ByForm.entry(format!("{:?}", C.form)).or_default();
				E.0 += Ia as usize;
				E.1 += Ic as usize;
			}
			Ha |= Ia;
			Hc |= Ic;
		}
		AppsAuto += Ha as usize;
		AppsCustom += Hc as usize;
	}
	println!("\napps with a file under any candidate (ids as written + the program's path forms), {:?}:", T.elapsed());
	println!("  an automatic file: {AppsAuto} of {};  a custom file: {AppsCustom} of {}", Apps.len(), Apps.len());
	for (Form, (a, C)) in &ByForm {
		println!("  candidate form {Form:<16} names an automatic file for {a} apps, a custom file for {C}");
	}
	let _ = Form::Aumid;

	println!("\n== 2. PARSERS against every real file");
	let (mut Files, mut CfbOk, mut DlOk, mut Entries, mut WithStream, mut PinnedEntries, mut EmptyDl) = (0, 0, 0, 0usize, 0usize, 0usize, 0);
	let mut Versions: std::collections::BTreeMap<u32, usize> = Default::default();
	let (mut NoDestlist, mut ZeroDestlist, mut NotUnderstood) = (0, 0, 0);
	let mut DeclaredMatch = 0;
	let mut CountMatch = 0;
	let mut PathNonempty = 0usize;
	let mut DocBlobs: Vec<Vec<u8>> = Vec::new();
	let mut PinBlobs: Vec<Vec<u8>> = Vec::new();
	if let Ok(Rd) = std::fs::read_dir(&AutoDir) {
		for E in Rd.flatten() {
			let Ok(Bytes) = std::fs::read(E.path()) else { continue };
			Files += 1;
			let Some((Dl, mut Streams)) = jumplists::read_destlist(&Bytes) else {
				if let Ok(mut Cf) = cfb::CompoundFile::open(std::io::Cursor::new(&Bytes[..])) {
					CfbOk += 1;
					match Cf.open_stream("/DestList") {
						Err(_) => NoDestlist += 1,
						Ok(mut St) => {
							let mut V = Vec::new();
							let _ = std::io::Read::read_to_end(&mut St, &mut V);
							if V.is_empty() { ZeroDestlist += 1 } else { NotUnderstood += 1 }
						}
					}
				}
				continue;
			};
			CfbOk += 1;
			DlOk += 1;
			*Versions.entry(Dl.version).or_default() += 1;
			if Dl.entries.is_empty() {
				EmptyDl += 1;
			}
			Entries += Dl.entries.len();
			PinnedEntries += Dl.entries.iter().filter(|E| E.pin.is_some()).count();
			if Dl.declared_pinned as usize == Dl.entries.iter().filter(|E| E.pin.is_some()).count() {
				DeclaredMatch += 1;
			}
			if Dl.declared_entries as usize == Dl.entries.len() {
				CountMatch += 1;
			}
			for En in &Dl.entries {
				if let Some(B) = Streams.get(En.number) {
					WithStream += 1;
					if En.pin.is_some() { PinBlobs.push(B) } else { DocBlobs.push(B) }
				}
				if !En.path.is_empty() {
					PathNonempty += 1;
				}
			}
		}
	}
	println!("automatic files read: {Files}; compound files that open: {CfbOk}; DestList that parses: {DlOk} (empty lists: {EmptyDl})");
	println!("DestList versions: {Versions:?}; compound files with no list: {NoDestlist} without a DestList stream, {ZeroDestlist} with an empty one, {NotUnderstood} with one that is not understood");
	println!("entries parsed: {Entries}; with a stream of that number: {WithStream}; with a path: {PathNonempty}; pinned: {PinnedEntries}; files where the header's pinned count matches ours: {DeclaredMatch} of {DlOk}; where its entry count matches ours: {CountMatch} of {DlOk}");

	println!("
== 2b. SHELL LINKS FROM MEMORY (IShellLink::Load of a memory stream, never resolved)");
	let Disk = fw_win::jumplists::lnk::RealDisk;
	let T = Instant::now();
	let Report = |Label: &str, Blobs: Vec<Vec<u8>>, Role: fw_win::jumplists::lnk::Role| {
		let Total = Blobs.len();
		let (mut Loaded, mut WithTarget, mut WithTitle, mut WithAumid, mut Separators, mut Items, mut Gone, mut Nothing) = (0, 0, 0, 0, 0, 0, 0, 0);
		for Chunk in Blobs.chunks(400) {
			let Chunk = Chunk.to_vec();
			let Facts = fw_win::sta::call(std::time::Duration::from_secs(60), move || fw_win::jumplists::lnk::read_links(&Chunk)).unwrap_or_default();
			for f in Facts.into_iter().flatten() {
				Loaded += 1;
				WithTarget += f.target.is_some() as usize;
				WithTitle += f.title.is_some() as usize;
				WithAumid += f.aumid.is_some() as usize;
				Separators += f.separator as usize;
				match fw_win::jumplists::lnk::classify(&f, Role, &Disk) {
					Ok(_) => Items += 1,
					Err(fw_win::jumplists::lnk::Dropped::TargetGone) => Gone += 1,
					Err(fw_win::jumplists::lnk::Dropped::NothingToOpen) => Nothing += 1,
				}
			}
		}
		println!("{Label:<26} links: {Total:>5}  loaded: {Loaded:>5}  with a path: {WithTarget:>5}  with a title: {WithTitle:>5}  with an id: {WithAumid:>4}  separators: {Separators:>3}  -> items: {Items:>5}, dropped: {Gone:>4} target gone + {Nothing:>4} nothing to open + {:>4} not loadable", Total - Loaded);
	};
	Report("pinned entries", PinBlobs, fw_win::jumplists::lnk::Role::Document);
	Report("other automatic entries", DocBlobs, fw_win::jumplists::lnk::Role::Document);
	let mut TaskBlobs: Vec<Vec<u8>> = Vec::new();
	if let Ok(Rd) = std::fs::read_dir(&CustomDir) {
		for E in Rd.flatten() {
			if let Ok(Bytes) = std::fs::read(E.path()) {
				for C in jumplists::custom::parse(&Bytes).categories {
					TaskBlobs.extend(C.links);
				}
			}
		}
	}
	Report("custom-file entries", TaskBlobs, fw_win::jumplists::lnk::Role::Task);
	println!("({:?} for all of them)", T.elapsed());
	let (mut Cfiles, mut Cempty, mut Ccomplete, mut Cats, mut Links, mut TasksFiles, mut NamedFiles, mut RecentMarks, mut FreqMarks) = (0, 0, 0, 0usize, 0usize, 0, 0, 0, 0);
	if let Ok(Rd) = std::fs::read_dir(&CustomDir) {
		for E in Rd.flatten() {
			let Ok(Bytes) = std::fs::read(E.path()) else { continue };
			Cfiles += 1;
			if Bytes.len() <= 24 {
				Cempty += 1;
				continue;
			}
			let f = jumplists::custom::parse(&Bytes);
			Ccomplete += f.complete as usize;
			Cats += f.categories.len();
			Links += f.categories.iter().map(|C| C.links.len()).sum::<usize>();
			use jumplists::custom::CategoryKind as K;
			TasksFiles += f.categories.iter().any(|C| C.kind == K::Tasks) as usize;
			NamedFiles += f.categories.iter().any(|C| matches!(C.kind, K::Named(_))) as usize;
			RecentMarks += f.categories.iter().any(|C| C.kind == K::Recent) as usize;
			FreqMarks += f.categories.iter().any(|C| C.kind == K::Frequent) as usize;
		}
	}
	println!("custom files read: {Cfiles} (empty: {Cempty}); read to the last footer: {Ccomplete} of {}; categories: {Cats}; shell links: {Links}", Cfiles - Cempty);
	println!("files with Tasks: {TasksFiles}; with own categories: {NamedFiles}; asking for Recent: {RecentMarks}; for Frequent: {FreqMarks}");

	if !std::env::args().any(|a| a == "--no-reader") {
		println!("\n== 3. THE READER (limit 10 per part), pinned apps then running apps");
		let mut Keys: Vec<(String, AppKey)> = Vec::new();
		Keys.push(("file manager".into(), AppKey::from_aumid("Microsoft.Windows.Explorer")));
		for (I, P) in pins::read_pins().iter().enumerate() {
			Keys.push((format!("pin #{}", I + 1), AppKey::from_pin(P)));
		}
		for (I, (_, Tasks)) in identity::running_groups().iter().enumerate() {
			let T = &Tasks[0];
			Keys.push((format!("running #{}", I + 1), AppKey { aumid: T.app_id.clone(), exe: T.exe.clone() }));
		}
		let SnapBefore = (snapshot(&AutoDir), snapshot(&CustomDir));
		println!("{:<12} {:<9} {:>5} {:>6} {:>6} {:>6} {:>7} {:>9} {:<8} {:>9}", "app", "file", "tasks", "cats", "pinned", "recent", "frequent", "which", "shell", "time");
		let mut Seen: HashSet<AppKey> = HashSet::new();
		let (mut Total, mut WithFile, mut WithItems) = (0, 0, 0);
		let mut Slowest = std::time::Duration::ZERO;
		for (Label, Key) in Keys {
			if !Seen.insert(Key.clone()) {
				continue;
			}
			Total += 1;
			for C in appid::candidates(Key.aumid.as_deref(), Key.exe.as_deref(), &Folders) {
				Asked.insert(appid::file_stem(C.id));
			}
			let T = Instant::now();
			let (List, Rep) = jumplists::read_detailed(&Real, &Key, 10, jumplists::BUDGET);
			let Took = T.elapsed();
			Slowest = Slowest.max(Took);
			let File = match (Rep.automatic_file, Rep.custom_file) {
				(true, true) => "auto+cust",
				(true, false) => "auto",
				(false, true) => "cust",
				(false, false) => "none",
			};
			WithFile += (File != "none") as usize;
			WithItems += (!List.is_empty()) as usize;
			let Shell = match (Rep.recent_answered, Rep.frequent_answered, Rep.out_of_time) {
				(_, _, true) => "timeout",
				(true, true, _) => "R+F",
				(true, false, _) => "R",
				(false, true, _) => "F",
				_ => "-",
			};
			println!(
				"{Label:<12} {File:<9} {:>5} {:>6} {:>6} {:>6} {:>7} {:>9} {Shell:<8} {:>9.1?}",
				List.tasks.len(),
				List.custom.len(),
				List.pinned.len(),
				List.recent.len(),
				List.frequent.len(),
				format!("{:?}", List.which),
				Took
			);
		}
		println!("distinct apps: {Total}; with a jump-list file: {WithFile}; with at least one item: {WithItems}; slowest read: {Slowest:.1?}");
		let SnapAfter = (snapshot(&AutoDir), snapshot(&CustomDir));
		let (Da, Dc) = (differences(&SnapBefore.0, &SnapAfter.0, &Asked), differences(&SnapBefore.1, &SnapAfter.1, &Asked));
		println!("files that differ between the start and the end of part 3 (size or last-write time), as (files of the apps asked about, all other files):");
		for (I, What) in ["changed", "added", "removed"].iter().enumerate() {
			println!("  {What:<8} automatic {:?}   custom {:?}", Da[I], Dc[I]);
		}
		println!("  (a reader that wrote would show in the first number alone; the second number is what Explorer and apps wrote meanwhile)");
	}

	let After = (count_files(&AutoDir), count_files(&CustomDir));
	println!("\nfiles after: {} automatic, {} custom ({})", After.0, After.1, if After == Before { "unchanged: the probe wrote nothing" } else { "CHANGED while the probe ran: Explorer or an app wrote one (the probe writes nothing)" });

}
