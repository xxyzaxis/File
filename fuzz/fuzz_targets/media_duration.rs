#![no_main]

use libfuzzer_sys::fuzz_target;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
	let mut r = Cursor::new(data);
	let _ = fw_core::media_duration::duration_100ns_reader(&mut r, data.len() as u64);
	let mut r = Cursor::new(data);
	let _ = fw_core::media_duration::duration_100ns_reader(&mut r, u64::MAX / 2);
});
