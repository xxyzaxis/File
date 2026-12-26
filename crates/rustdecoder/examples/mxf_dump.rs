fn main() {

	let mut A = std::env::args().skip(1);
	let Path = A.next().expect("usage: mxf_dump <file> [n]");
	let N: usize = A.next().and_then(|S| S.parse().ok()).unwrap_or(5);
	let mut F = std::fs::File::open(&Path).unwrap();
	let M = match rustdecoder::mxf::parse(&mut F) {
		Ok(M) => M,
		Err(E) => return println!("failed: {E}"),
	};
	let Hex = |U: &[u8]| U.iter().map(|B| format!("{B:02x}")).collect::<Vec<_>>().join(" ");
	println!("run-in {} pattern {:?} incomplete {} index segments {} entries (total, temporal, random access) {:?} ebc {}", M.run_in, M.pattern, M.incomplete, M.index_segments, M.index_entries, M.edit_unit_byte_count);
	for P in &M.partitions {
		println!("  {:?} at {} closed {} complete {} hdr {} idx {} bodySID {} idxSID {} bodyoff {}", P.kind, P.pos, P.closed, P.complete, P.header_byte_count, P.index_byte_count, P.body_sid, P.index_sid, P.body_offset);
	}
	for C in &M.essence_containers {
		println!("  essence container {}", Hex(C));
	}
	for (T, Tr) in M.tracks.iter().zip(&M.movie.tracks) {
		println!("track {} num {:08x} {:?} edit rate {:?} dur {} wrap {:?} codec {:?} fourcc {}", T.track_id, T.track_number, T.kind, T.edit_rate, T.duration, T.wrapping, T.codec, String::from_utf8_lossy(&Tr.fourcc));
		println!("  container {}", Hex(&T.essence_container));
		if let Some(P) = &T.picture {
			println!("  picture {P:?}\n  coding {}", Hex(&P.coding));
		}
		if let Some(S) = &T.sound {
			println!("  sound {S:?}");
		}
		println!("  {}x{} par {:?} ts {} ch {} rate {} samples {}", Tr.width, Tr.height, Tr.par, Tr.timescale, Tr.channels, Tr.sample_rate, Tr.samples.len());
		for (I, S) in Tr.samples.iter().take(N).enumerate() {
			println!("    {I}: off {} size {} dts {} pts {} key {}", S.offset, S.size, S.dts, S.pts, S.key);
		}
	}

}
