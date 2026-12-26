use crate::dcjpeg::sample_row;
use crate::desktop::grid::scaled;
use crate::format::{duration_secs_from_100ns, filetime_to_unix_ms};

#[kani::proof]
fn sample_row_stays_inside_the_block_rows() {

	let (J, Oh, Rows): (usize, usize, usize) = (kani::any(), kani::any(), kani::any());
	kani::assume(Oh > 0 && Oh < 1 << 20 && J < Oh && Rows > 0 && Rows < 1 << 20);
	assert!(sample_row(J, Oh, Rows) < Rows);

}

#[kani::proof]
fn scaled_does_not_overflow() {

	let (V, Pct): (u32, u32) = (kani::any(), kani::any());
	kani::assume(V < 1 << 20 && Pct <= 1000);
	let R = scaled(V, Pct);
	assert!(u64::from(R) == (u64::from(V) * u64::from(Pct) * 2 + 100) / 200);

}

#[kani::proof]
fn duration_from_ticks_never_overflows() {

	let Ticks: u64 = kani::any();
	match duration_secs_from_100ns(Ticks) {
		None => assert!(Ticks == 0),
		Some(S) => assert!(Ticks != 0 && S >= 1),
	}

}

#[kani::proof]
fn filetime_conversion_never_panics() {

	let Ft: u64 = kani::any();
	let Ms = filetime_to_unix_ms(Ft);
	assert!(Ms >= -11_644_473_600_000);

}
