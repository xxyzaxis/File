use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, anyhow};
use filmcraft_media::reader::{ByteReader, open_reader_within};

use crate::source::Media;

const BLOCK: u64 = 1 << 20;

pub struct HttpReader {
	url: String,
	len: u64,
	agent: ureq::Agent,
	blocks: Mutex<VecDeque<(u64, Arc<Vec<u8>>)>>,
}

fn agent() -> ureq::Agent {
	ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).timeout_recv_body(Some(Duration::from_secs(120))).http_status_as_error(false).build().into()
}

fn total_of(ContentRange: &str) -> Option<u64> {
	ContentRange.rsplit('/').next()?.trim().parse().ok()
}

impl HttpReader {
	pub fn open(Url: &str) -> anyhow::Result<HttpReader> {

		let agent = agent();
		let Resp = agent.get(Url).header("Range", "bytes=0-0").call().with_context(|| Url.to_string())?;
		if Resp.status().as_u16() != 206 {
			return Err(anyhow!("the stream did not answer a range (HTTP {})", Resp.status().as_u16()));
		}
		let Len = Resp.headers().get("content-range").and_then(|V| V.to_str().ok()).and_then(total_of).ok_or_else(|| anyhow!("the stream did not say its length"))?;
		Ok(HttpReader { url: Url.to_string(), len: Len, agent, blocks: Mutex::new(VecDeque::new()) })

	}

	fn block(&self, Start: u64) -> io::Result<Arc<Vec<u8>>> {

		if let Some(B) = self.blocks.lock().unwrap().iter().find(|(S, _)| *S == Start).map(|(_, B)| B.clone()) {
			return Ok(B);
		}
		let End = (Start + BLOCK).min(self.len) - 1;
		let Resp = self.agent.get(&self.url).header("Range", format!("bytes={Start}-{End}")).call().map_err(io::Error::other)?;
		if Resp.status().as_u16() != 206 {
			return Err(io::Error::other(format!("HTTP {}", Resp.status().as_u16())));
		}
		let mut Data = Vec::with_capacity((End + 1 - Start) as usize);
		io::Read::read_to_end(&mut Resp.into_body().into_reader(), &mut Data)?;
		if Data.len() as u64 != End + 1 - Start {
			return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the stream sent less than asked"));
		}
		let B = Arc::new(Data);
		let mut Kept = self.blocks.lock().unwrap();
		Kept.push_back((Start, B.clone()));
		while Kept.len() > 16usize {
			Kept.pop_front();
		}
		Ok(B)

	}
}

impl ByteReader for HttpReader {
	fn len(&self) -> u64 {
		self.len
	}

	fn read_at(&self, Offset: u64, Buf: &mut [u8]) -> io::Result<()> {

		if Offset + Buf.len() as u64 > self.len {
			return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "read past the end of the stream"));
		}
		let mut Done = 0usize;
		while Done < Buf.len() {
			let At = Offset + Done as u64;
			let Start = At - At % BLOCK;
			let B = self.block(Start)?;
			let From = (At - Start) as usize;
			let N = (B.len() - From).min(Buf.len() - Done);
			Buf[Done..Done + N].copy_from_slice(&B[From..From + N]);
			Done += N;
		}
		Ok(())

	}
}

pub fn open_stream(Url: &str, Name: &str) -> anyhow::Result<Media> {

	crate::png::register();
	let Reader = HttpReader::open(Url)?;
	let Src = open_reader_within(Name, Arc::new(Reader), &filmcraft_codecs::reader_openers(), &filmcraft_codecs::openers(), crate::source::WHOLE_FILE_MAX)
		.map_err(|E| anyhow!("{Name}: {E}"))?;
	Ok(Media::from_source(Src))

}

pub fn head(Url: &str, N: usize) -> Vec<u8> {

	let Ok(R) = HttpReader::open(Url) else { return Vec::new() };
	let N = (N as u64).min(R.len) as usize;
	let mut Buf = vec![0u8; N];
	if R.read_at(0, &mut Buf).is_ok() { Buf } else { Vec::new() }

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::{BufRead, BufReader, Write};

	#[test]
	fn a_stream_is_read_in_blocks_across_their_edges() {

		let Body: Vec<u8> = (0..(3 * BLOCK + 123) as u32).map(|I| (I.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
		let Listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let Port = Listener.local_addr().unwrap().port();
		let Served = Arc::new(Body.clone());
		let Asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
		let Counted = Asked.clone();
		std::thread::spawn(move || {
			for C in Listener.incoming().flatten() {
				let (B, N) = (Served.clone(), Counted.clone());
				std::thread::spawn(move || {
					let mut R = BufReader::new(C.try_clone().unwrap());
					let (mut Range, mut Line) = ((0usize, 0usize), String::new());
					loop {
						Line.clear();
						if R.read_line(&mut Line).unwrap_or(0) == 0 || Line.trim().is_empty() {
							break;
						}
						if let Some(V) = Line.to_ascii_lowercase().strip_prefix("range: bytes=") {
							let (A, Z) = V.trim().split_once('-').unwrap();
							Range = (A.parse().unwrap(), Z.parse().unwrap());
						}
					}
					N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
					let (A, Z) = Range;
					let mut C = C;
					let _ = C.write_all(format!("HTTP/1.1 206 P\r\nContent-Length: {}\r\nContent-Range: bytes {A}-{Z}/{}\r\nConnection: close\r\n\r\n", Z + 1 - A, B.len()).as_bytes());
					let _ = C.write_all(&B[A..=Z]);
				});
			}
		});
		let R = HttpReader::open(&format!("http://127.0.0.1:{Port}/s")).unwrap();
		assert_eq!(R.len(), Body.len() as u64);
		let mut Buf = vec![0u8; 5000];
		R.read_at(BLOCK - 2000, &mut Buf).unwrap();
		assert_eq!(Buf, Body[(BLOCK - 2000) as usize..(BLOCK + 3000) as usize]);
		let Before = Asked.load(std::sync::atomic::Ordering::SeqCst);
		let mut Small = vec![0u8; 10];
		R.read_at(100, &mut Small).unwrap();
		assert_eq!(Small, Body[100..110]);
		assert_eq!(Asked.load(std::sync::atomic::Ordering::SeqCst), Before, "a kept block is not asked again");
		let mut Tail = vec![0u8; 123];
		R.read_at(3 * BLOCK, &mut Tail).unwrap();
		assert_eq!(Tail, Body[(3 * BLOCK) as usize..]);
		assert!(R.read_at(Body.len() as u64 - 5, &mut [0u8; 10]).is_err());

	}
}
