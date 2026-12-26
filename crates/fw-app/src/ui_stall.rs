use std::time::{Duration, Instant};

use gpui::App;

const TICK: Duration = Duration::from_millis(10);

fn limit_from(Text: &str) -> Duration {
	match Text.trim().parse::<u64>() {
		Ok(Ms) if Ms >= 10 => Duration::from_millis(Ms),
		_ => Duration::from_millis(50u64),
	}
}

fn held(Took: Duration) -> Duration {
	Took.saturating_sub(TICK)
}

pub fn start(Cx: &mut App) {

	let Some(Text) = std::env::var_os("FOLDWICK_TRACE_STALL") else { return };
	let Limit = limit_from(&Text.to_string_lossy());
	log::warn!("stall trace on: the UI thread held for more than {} ms is logged", Limit.as_millis());
	Cx.spawn(async move |Cx| {
		let mut Longest = Duration::ZERO;
		loop {
			let T = Instant::now();
			Cx.background_executor().timer(TICK).await;
			let Late = held(T.elapsed());
			if Late >= Limit {
				Longest = Longest.max(Late);
				log::warn!("ui stall: the UI thread was held for {} ms (longest so far {} ms)", Late.as_millis(), Longest.as_millis());
			}
		}
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_limit_reads_a_number_or_falls_back() {

		assert_eq!(limit_from("1"), Duration::from_millis(50));
		assert_eq!(limit_from("true"), Duration::from_millis(50));
		assert_eq!(limit_from(""), Duration::from_millis(50));
		assert_eq!(limit_from(" 200 "), Duration::from_millis(200));
		assert_eq!(limit_from("10"), Duration::from_millis(10));

	}

	#[test]
	fn a_tick_that_came_on_time_held_nothing() {

		assert_eq!(held(Duration::from_millis(9)), Duration::ZERO);
		assert_eq!(held(Duration::from_millis(10)), Duration::ZERO);
		assert_eq!(held(Duration::from_millis(1510)), Duration::from_millis(1500));

	}
}
