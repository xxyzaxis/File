use std::path::PathBuf;
use std::time::Duration;

use fw_win::ctxmenu::{self, ShellTarget};

fn main() {

	let Items: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
	let (Tx, Rx) = std::sync::mpsc::channel();
	fw_win::sta::run(move |Owner| {
		let Out = match ctxmenu::build(Owner, &ShellTarget::Items(Items), false) {
			Ok((Session, Rows)) => {
				ctxmenu::release(Session);
				Rows.iter().filter(|R| !R.label.is_empty()).map(|R| format!("{} [{}]", R.label, R.verb)).collect()
			}
			Err(E) => vec![format!("error: {E}")],
		};
		let _ = Tx.send(Out);
	});
	for Row in Rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| vec!["(no answer)".into()]) {
		println!("{Row}");
	}

}
