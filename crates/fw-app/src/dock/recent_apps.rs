use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fw_win::dock::DockItem;
use fw_win::dock::recents::{self, Noted, Recent};

const ORDER_WRITE_EVERY: Duration = Duration::from_secs(60);

struct State {
	loaded: bool,
	list: Vec<Recent>,
	written: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State { loaded: false, list: Vec::new(), written: None });

fn path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join(recents::FILE))
}

pub fn ensure_loaded() {

	if STATE.lock().unwrap_or_else(|P| P.into_inner()).loaded {
		return;
	}
	let Read = path().map(|P| recents::load(&P, |F| F.exists())).unwrap_or_default();
	let mut St = STATE.lock().unwrap_or_else(|P| P.into_inner());
	if !St.loaded {
		St.loaded = true;
		for R in Read {
			if !St.list.iter().any(|K| K.key == R.key) {
				St.list.push(R);
			}
		}
		St.list.sort_by(|A, B| B.used_ms.cmp(&A.used_ms));
		St.list.truncate(recents::KEPT);
	}

}

fn now_ms() -> u64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis() as u64).unwrap_or(0)
}

fn writes_now(noted: Noted, SinceLast: Option<Duration>) -> bool {
	match noted {
		Noted::Nothing => false,
		Noted::Apps => true,
		Noted::Order => SinceLast.is_none_or(|D| D >= ORDER_WRITE_EVERY),
	}
}

pub fn with_recents(Items: Vec<DockItem>, Elsewhere: &[String], Cx: &gpui::App) -> Vec<DockItem> {

	let (recent, ToWrite) = {
		let mut St = STATE.lock().unwrap_or_else(|P| P.into_inner());
		if !St.loaded {
			return Items;
		}
		let noted = recents::note(&mut St.list, &Items, now_ms());
		let Write = writes_now(noted, St.written.map(|T| T.elapsed()));
		if Write {
			St.written = Some(Instant::now());
		}
		(recents::idle(&St.list, &Items, Elsewhere, recents::SHOWN), Write.then(|| St.list.clone()))
	};
	if let (Some(List), Some(path)) = (ToWrite, path()) {
		Cx.background_executor()
			.spawn(async move {
				if let Err(E) = recents::save(&path, &List) {
					log::warn!("dock: the recent apps could not be written: {E}");
				}
			})
			.detach();
	}
	recents::place(Items, recent)

}

#[cfg(test)]
mod tests {
	use super::{ORDER_WRITE_EVERY, writes_now};
	use fw_win::dock::recents::Noted;
	use std::time::Duration;

	#[test]
	fn a_new_app_is_written_at_once_and_a_new_order_only_now_and_then() {

		assert!(!writes_now(Noted::Nothing, None));
		assert!(writes_now(Noted::Apps, Some(Duration::from_secs(1))));
		assert!(writes_now(Noted::Order, None), "nothing was written yet");
		assert!(!writes_now(Noted::Order, Some(Duration::from_secs(5))));
		assert!(writes_now(Noted::Order, Some(ORDER_WRITE_EVERY)));

	}
}
