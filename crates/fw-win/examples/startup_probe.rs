use fw_win::startup::collect::RegistryRead;
use fw_win::startup::model::{Hive, Presence, Running, ShortcutState, View};
use fw_win::startup::plan;
use fw_win::startup::system::SystemRegistry;
use fw_win::startup::{Names, Source, counts_by_source, format_plan, format_summary};

fn main() {

	let names = if std::env::args().any(|A| A == "--names") { Names::Show } else { Names::Hide };
	let T = std::time::Instant::now();
	let Entries = fw_win::startup::list();
	let Took = T.elapsed();
	println!("== START-UP LIST (read in {Took:?}; safe mode: {})", fw_win::startup::is_safe_mode());
	println!("{:<26} {:>5} {:>7} {:>8} {:>8} {:>7} {:>8}", "source", "total", "enabled", "disabled", "unknown", "missing", "running");
	let Counts = counts_by_source(&Entries);
	for (S, C) in &Counts {
		println!("{:<26} {:>5} {:>7} {:>8} {:>8} {:>7} {:>8}", S.label(), C.total, C.enabled, C.disabled, C.approval_unknown, C.missing_program, C.already_running);
	}
	let Total: usize = Counts.iter().map(|(_, C)| C.total).sum();
	println!("{:<26} {:>5}", "all sources", Total);

	let Tm = |S: &Source| matches!(S, Source::RunMachine | Source::RunMachine32 | Source::RunUser | Source::StartupFolderUser | Source::StartupFolderCommon);
	let (mut N, mut On, mut Off) = (0, 0, 0);
	for (S, C) in Counts.iter().filter(|(S, _)| Tm(S)) {
		let _ = S;
		N += C.total;
		On += C.enabled;
		Off += C.disabled;
	}
	println!("\nTask Manager comparison (Run keys + Startup folders only; packaged apps' start-up tasks are not listed by this module): {N} entries, {On} enabled, {Off} disabled");

	println!("\n== DIAGNOSTICS");
	let Reg = SystemRegistry;
	if let Some((Hive, _, Key)) = Source::RunUser.registry_key() {
		let Native = Reg.values(Hive, View::Native, Key).map(|V| V.len());
		let Wow = Reg.values(Hive, View::Wow32, Key).map(|V| V.len());
		println!("  HKCU Run values: native view {Native:?}, 32-bit view {Wow:?} (equal = the same key, so only the native view is listed)");
	}
	println!("  HKCU Policies Run exists: {}", Reg.values(Hive::CurrentUser, View::Native, Source::PolicyRunUser.registry_key().map_or("", |k| k.2)).is_some());
	println!("  shortcuts that could not be read: {}", Entries.iter().filter(|e| e.shortcut == ShortcutState::Unreadable).count());
	println!("  programs whose existence is unknown: {}", Entries.iter().filter(|e| e.presence == Presence::Unknown).count());
	println!("  entries that name no program: {}", Entries.iter().filter(|e| e.file_path.is_none() && e.program.is_empty()).count());
	println!("  entries whose program has a same-named process with an unreadable path (counted as running by the plan): {}", Entries.iter().filter(|e| e.running == Running::Maybe).count());
	println!("  shortcuts that ask to run as administrator (skipped by the plan): {}", Entries.iter().filter(|e| e.run_as_admin).count());

	println!("\n== PLAN (dry run: nothing is started, nothing is deleted)");
	let Opts = fw_win::startup::session_options();
	let P = plan::build(&Entries, &Opts);
	println!("  {}", format_summary(&P.summary()));
	print!("{}", format_plan(&Entries, &P, names));

}
