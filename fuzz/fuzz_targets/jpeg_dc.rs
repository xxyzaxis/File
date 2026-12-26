#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
	let mut bytes = vec![0xFF, 0xD8];
	bytes.extend_from_slice(data);
	for skip_rows in [false, true] {
		let _ = fw_core::dcjpeg::decode(&bytes, 64, 1, skip_rows, &|| {});
	}
});
