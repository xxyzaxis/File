use std::sync::Mutex;
use std::time::{Duration, Instant};

static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

pub fn always_shown() -> bool {

	let mut Cache = CACHE.lock().unwrap_or_else(|E| E.into_inner());
	if let Some((At, Shown)) = *Cache
		&& At.elapsed() < Duration::from_secs(5)
	{
		return Shown;
	}
	let Shown = windows_registry::CURRENT_USER
		.open(r"Control Panel\Accessibility")
		.and_then(|K| K.get_u32("DynamicScrollbars"))
		.is_ok_and(|V| V == 0);
	*Cache = Some((Instant::now(), Shown));
	Shown

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_answer_is_read_and_kept() {

		let First = super::always_shown();
		assert_eq!(super::always_shown(), First);

	}
}
