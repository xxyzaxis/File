use std::io::Read;
use std::path::Path;

pub fn has_shared_extension(path: &Path) -> bool {
	path.extension().and_then(|E| E.to_str()).is_some_and(|E| E.eq_ignore_ascii_case("ts") || E.eq_ignore_ascii_case("mts"))
}

pub fn is_transport_stream_file(path: &Path) -> bool {

	if !has_shared_extension(path) || !path.is_file() {
		return false;
	}
	let mut Head = [0u8; 600];
	let Ok(mut File) = std::fs::File::open(path) else { return false };
	let N = File.read(&mut Head).unwrap_or(0);
	is_transport_stream(&Head[..N])

}

fn is_transport_stream(Head: &[u8]) -> bool {

	let Synced = |Start: usize, Step: usize| (0..3).all(|K| Head.get(Start + K * Step) == Some(&0x47));
	Synced(0, 188) || Synced(4, 192)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_stream_is_told_from_a_source_file() {

		let Dir = std::env::temp_dir().join(format!("fw-mpegts-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let mut Stream = vec![0u8; 600];
		let mut Stamped = vec![0u8; 600];
		for K in 0..3 {
			Stream[K * 188] = 0x47;
			Stamped[4 + K * 192] = 0x47;
		}
		for (Name, Bytes) in [("clip.ts", &Stream), ("clip.MTS", &Stamped)] {
			std::fs::write(Dir.join(Name), Bytes).unwrap();
			assert!(is_transport_stream_file(&Dir.join(Name)), "{Name}");
		}
		std::fs::write(Dir.join("app.ts"), "export const a = 1;\n").unwrap();
		assert!(!is_transport_stream_file(&Dir.join("app.ts")));
		std::fs::write(Dir.join("clip.bin"), &Stream).unwrap();
		assert!(!is_transport_stream_file(&Dir.join("clip.bin")), "other extensions are left to their own type");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
