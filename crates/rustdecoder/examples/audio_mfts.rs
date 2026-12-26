#[cfg(windows)]
fn main() {
	for (Name, Found) in rustdecoder::audio::installed_decoders() {
		println!("{Name:8} {}", if Found.is_empty() { "none".to_string() } else { Found.join(", ") });
	}
}
#[cfg(not(windows))]
fn main() {}
