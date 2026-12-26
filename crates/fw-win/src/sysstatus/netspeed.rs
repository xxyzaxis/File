use std::time::Instant;

use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Adapter {
	luid: u64,
	received: u64,
	sent: u64,
}

#[derive(Clone, Debug)]
pub struct Counters {
	at: Instant,
	adapters: Vec<Adapter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rate {
	pub down: u64,
	pub up: u64,
}

pub fn read() -> Option<Counters> {

	let mut Table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
	if unsafe { GetIfTable2(&mut Table) }.is_err() || Table.is_null() {
		return None;
	}
	let At = Instant::now();
	let Adapters: Vec<Adapter> = unsafe {
		let Rows = std::slice::from_raw_parts((&raw const (*Table).Table).cast::<MIB_IF_ROW2>(), (*Table).NumEntries as usize);
		let Adapters = Rows
			.iter()
			.filter(|R| R.InterfaceAndOperStatusFlags._bitfield & 1u8 != 0 && R.OperStatus == IfOperStatusUp)
			.map(|R| Adapter { luid: R.InterfaceLuid.Value, received: R.InOctets, sent: R.OutOctets })
			.collect();
		FreeMibTable(Table.cast());
		Adapters
	};
	(!Adapters.is_empty()).then_some(Counters { at: At, adapters: Adapters })

}

pub fn rate(Before: &Counters, Now: &Counters) -> Option<Rate> {

	let Secs = Now.at.saturating_duration_since(Before.at).as_secs_f64();
	if Secs <= 0.0 {
		return None;
	}
	let (mut Received, mut Sent) = (0u64, 0u64);
	for A in &Now.adapters {
		if let Some(B) = Before.adapters.iter().find(|B| B.luid == A.luid) {
			Received = Received.saturating_add(A.received.saturating_sub(B.received));
			Sent = Sent.saturating_add(A.sent.saturating_sub(B.sent));
		}
	}
	Some(Rate { down: (Received as f64 / Secs) as u64, up: (Sent as f64 / Secs) as u64 })

}

#[cfg(test)]
mod tests {
	use std::time::{Duration, Instant};

	use super::{Adapter, Counters, Rate, rate};

	fn counters(At: Instant, Adapters: &[(u64, u64, u64)]) -> Counters {
		Counters { at: At, adapters: Adapters.iter().map(|&(Luid, Received, Sent)| Adapter { luid: Luid, received: Received, sent: Sent }).collect() }
	}

	#[test]
	fn the_speed_is_the_bytes_of_every_card_over_the_time_between_the_readings() {

		let T = Instant::now();
		let Before = counters(T, &[(1, 1_000, 500), (2, 0, 0)]);
		let Now = counters(T + Duration::from_secs(2), &[(1, 5_000, 1_500), (2, 2_000, 0)]);
		assert_eq!(rate(&Before, &Now), Some(Rate { down: 3_000, up: 500 }));
		assert_eq!(rate(&Now, &counters(T + Duration::from_secs(3), &[(1, 5_000, 1_500), (2, 2_000, 0)])), Some(Rate::default()), "an idle network");

	}

	#[test]
	fn a_card_that_came_up_or_started_counting_again_makes_no_jump() {

		let T = Instant::now();
		let Later = T + Duration::from_secs(1);
		let Before = counters(T, &[(1, 9_000, 9_000)]);
		assert_eq!(rate(&Before, &counters(Later, &[(1, 9_100, 9_010), (2, 7_000_000, 7_000_000)])), Some(Rate { down: 100, up: 10 }), "a new card");
		assert_eq!(rate(&Before, &counters(Later, &[(1, 40, 9_010)])), Some(Rate { down: 0, up: 10 }), "a counter that began again");
		assert_eq!(rate(&Before, &counters(Later, &[(2, 50, 50)])), Some(Rate::default()), "another card altogether");

	}

	#[test]
	fn two_readings_at_the_same_moment_have_no_speed() {

		let T = Instant::now();
		assert_eq!(rate(&counters(T, &[(1, 0, 0)]), &counters(T, &[(1, 10, 10)])), None);
		assert_eq!(rate(&counters(T + Duration::from_secs(1), &[(1, 0, 0)]), &counters(T, &[(1, 10, 10)])), None);

	}

	#[test]
	#[ignore]
	fn read_this_pcs_speed() {

		let Began = Instant::now();
		let Before = super::read();
		println!("{Before:?} in {:?}", Began.elapsed());
		std::thread::sleep(Duration::from_secs(1));
		let Again = Instant::now();
		let Now = super::read();
		println!("{:?}, the second reading in {:?}", Before.zip(Now).and_then(|(a, b)| rate(&a, &b)), Again.elapsed());

	}
}
