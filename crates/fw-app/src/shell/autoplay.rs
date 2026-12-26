use fw_win::autoplay::Arrival;
use fw_win::shellhost::ShellMode;

pub fn arrived(Letter: char) {

	if std::env::var_os(fw_win::shellhost::ready::VAR).is_none() || super::live::current() != Some(ShellMode::Shell) {
		return;
	}
	std::thread::spawn(move || match fw_win::autoplay::on_removable_arrival() {
		Arrival::Nothing => log::info!("shell: a removable drive came; AutoPlay says to do nothing"),
		Arrival::OpenDrive => {
			log::info!("shell: a removable drive came; it opens (AutoPlay)");
			crate::dock::actions::run_foldwick(vec![format!("{Letter}:\\")]);
		}
	});

}
