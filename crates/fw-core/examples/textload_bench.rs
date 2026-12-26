fn main() {

	let P = std::env::args().nth(1).expect("dosya");
	let T = std::time::Instant::now();
	let F = fw_core::textload::TextFile::open(std::path::Path::new(&P)).unwrap();
	F.index_chunk();
	let First = F.line(0).unwrap();
	let Ready = T.elapsed();
	F.index_all();
	println!("ilk satır {:?} sonra hazır ({} bayt), tüm dizin {:?}, {} satır, {}", Ready, First.len(), T.elapsed(), F.line_count(), F.encoding_name());

}
