use std::sync::Mutex;
use std::time::Instant;

static STATE: Mutex<Option<(Instant, Vec<&'static str>)>> = Mutex::new(None);

fn on() -> bool {

	static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*ON.get_or_init(|| std::env::var_os("FOLDWICK_LOOK_TRACE").is_some())

}

pub fn start() {
	if on() {
		*STATE.lock().unwrap_or_else(|E| E.into_inner()) = Some((Instant::now(), Vec::new()));
	}
}

pub fn mark(What: &'static str) {

	if !on() {
		return;
	}
	let mut G = STATE.lock().unwrap_or_else(|E| E.into_inner());
	if let Some((T, Seen)) = G.as_mut() {
		if !Seen.contains(&What) {
			Seen.push(What);
			eprintln!("look: {What} {:.1} ms", T.elapsed().as_secs_f64() * 1000.0);
		}
	}

}
