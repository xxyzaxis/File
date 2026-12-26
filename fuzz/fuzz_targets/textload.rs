#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
	let _ = fw_core::textload::detect_and_decode(data);
	let _ = fw_core::wintags::ini_text(data);
});
