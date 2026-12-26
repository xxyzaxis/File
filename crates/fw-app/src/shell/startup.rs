use std::io::Write as _;

use fw_win::startup::{self, FileSessionMarker, RegistryRunOnce, ShellLauncher, ShellModeToken, ThreadPacer};

pub const LOG_FILE: &str = "shell-startup.log";

pub fn run_once_per_sign_in(Ready: Option<std::sync::mpsc::Receiver<()>>) {

	let Spawned = std::thread::Builder::new().name("start-up programs".into()).spawn(move || {
		let Token = match ShellModeToken::detect() {
			Ok(T) => T,
			Err(Why) => {
				log::info!("shell: the start-up programs are not started by foldwick: {Why:?}");
				return;
			}
		};
		let Some(Dir) = crate::settings::local_data_dir() else {
			log::warn!("shell: the start-up programs were not started: no data folder to remember this sign-in in");
			return;
		};
		let Keep = crate::settings::app_dir().unwrap_or_else(|| Dir.clone());
		let File = FileSessionMarker::FILE_NAME;
		if !Keep.join(File).exists() && Dir.join(File).exists() {
			let _ = std::fs::create_dir_all(&Keep);
			let _ = std::fs::copy(Dir.join(File), Keep.join(File));
		}
		let Some(mut Marker) = FileSessionMarker::for_this_sign_in(&Keep) else {
			log::warn!("shell: the start-up programs were not started: this sign-in could not be told apart from the next one");
			return;
		};
		let Entries = startup::list();
		let Plan = startup::plan::shell_plan(&Entries, startup::session_options(), fw_win::desktop::wallhost::is_running());
		let mut Launcher = ShellLauncher::new(&Token);
		let mut Store = RegistryRunOnce::new(&Token);
		let mut Pacer = ThreadPacer::new(Ready, None);
		match startup::run_session(&Entries, &Plan, &mut Launcher, &mut Store, &mut Pacer, &mut Marker) {
			None => log::info!("shell: the start-up programs ran already in this sign-in"),
			Some(Report) => {
				log::info!(
					"shell: start-up programs: {} listed, {} started, {} failed{} (details in {LOG_FILE})",
					Entries.len(),
					Report.launched(),
					Report.failed(),
					if Report.stopped_early { ", stopped early" } else { "" }
				);
				let Text = Report.log_lines(&Entries).join("\r\n");
				let Written = std::fs::File::create(Dir.join(LOG_FILE)).and_then(|mut F| F.write_all(Text.as_bytes()));
				if let Err(E) = Written {
					log::warn!("shell: {LOG_FILE} could not be written: {E}");
				}
			}
		}
	});
	if let Err(E) = Spawned {
		log::warn!("shell: the start-up programs' thread did not start: {E}");
	}

}
