use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use flate2::{Compress, Compression, FlushCompress, Status};

const BLOCK: usize = if cfg!(test) { 64 << 10 } else { 1 << 20 };
const WINDOW: usize = 32 << 10;

struct Job {
	seq: u64,
	dict: Vec<u8>,
	data: Vec<u8>,
	last: bool,
}

type Done = (u64, io::Result<Vec<u8>>);

pub(crate) struct Totals {
	pub size: u64,
	pub crc: u32,
}

struct Pool {
	jobs: Option<SyncSender<Job>>,
	workers: Vec<JoinHandle<()>>,
}

impl Drop for Pool {
	fn drop(&mut self) {

		self.jobs = None;
		for W in self.workers.drain(..) {
			let _ = W.join();
		}

	}
}

pub(crate) struct ParDeflate<W: Write> {
	out: W,
	block: Vec<u8>,
	tail: Vec<u8>,
	done: Receiver<Done>,
	back: BTreeMap<u64, Vec<u8>>,
	sent: u64,
	written: u64,
	ahead: u64,
	crc: crc32fast::Hasher,
	size: u64,
	pool: Pool,
}

impl<W: Write> ParDeflate<W> {
	pub(crate) fn new(Out: W, Level: u32) -> Self {

		let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(1, 32);
		let (Jobs, Inbox) = mpsc::sync_channel::<Job>(Threads);
		let Inbox = Arc::new(Mutex::new(Inbox));
		let (Report, Done) = mpsc::channel::<Done>();
		let Workers = (0..Threads)
			.map(|_| {
				let (Inbox, Report) = (Inbox.clone(), Report.clone());
				std::thread::spawn(move || work(&Inbox, &Report, Level))
			})
			.collect();
		Self {
			out: Out,
			block: Vec::with_capacity(BLOCK),
			tail: Vec::new(),
			done: Done,
			back: BTreeMap::new(),
			sent: 0,
			written: 0,
			ahead: Threads as u64 * 2,
			crc: crc32fast::Hasher::new(),
			size: 0,
			pool: Pool { jobs: Some(Jobs), workers: Workers },
		}

	}

	fn send(&mut self, Last: bool) -> io::Result<()> {

		let Data = std::mem::replace(&mut self.block, if Last { Vec::new() } else { Vec::with_capacity(BLOCK) });
		let Dict = std::mem::replace(&mut self.tail, Data[Data.len().saturating_sub(WINDOW)..].to_vec());
		let Jobs = self.pool.jobs.as_ref().ok_or_else(stopped)?;
		Jobs.send(Job { seq: self.sent, dict: Dict, data: Data, last: Last }).map_err(|_| stopped())?;
		self.sent += 1;
		self.write_back(false)

	}

	fn write_back(&mut self, All: bool) -> io::Result<()> {
		loop {
			while let Ok((Seq, R)) = self.done.try_recv() {
				self.back.insert(Seq, R?);
			}
			while let Some(Packed) = self.back.remove(&self.written) {
				self.out.write_all(&Packed)?;
				self.written += 1;
			}
			let Out = self.sent - self.written;
			if Out == 0 || (!All && Out < self.ahead) {
				return Ok(());
			}
			let (Seq, R) = self.done.recv().map_err(|_| stopped())?;
			self.back.insert(Seq, R?);
		}
	}

	pub(crate) fn finish(mut self) -> io::Result<(W, Totals)> {

		self.send(true)?;
		self.write_back(true)?;
		let Totals = Totals { size: self.size, crc: self.crc.clone().finalize() };
		let ParDeflate { out: Out, pool: Pool, .. } = self;
		drop(Pool);
		Ok((Out, Totals))

	}
}

impl<W: Write> Write for ParDeflate<W> {
	fn write(&mut self, Buf: &[u8]) -> io::Result<usize> {

		let N = Buf.len().min(BLOCK - self.block.len());
		self.block.extend_from_slice(&Buf[..N]);
		self.crc.update(&Buf[..N]);
		self.size += N as u64;
		if self.block.len() == BLOCK {
			self.send(false)?;
		}
		Ok(N)

	}

	fn flush(&mut self) -> io::Result<()> {

		self.write_back(false)?;
		self.out.flush()

	}
}

fn stopped() -> io::Error {
	io::Error::other("the compression threads stopped")
}

fn work(Inbox: &Mutex<Receiver<Job>>, Report: &Sender<Done>, Level: u32) {

	let mut C = Compress::new(Compression::new(Level.min(9)), false);
	loop {
		let Job = Inbox.lock().unwrap_or_else(|E| E.into_inner()).recv();
		let Ok(Job) = Job else { return };
		let R = deflate_block(&mut C, &Job);
		if Report.send((Job.seq, R)).is_err() {
			return;
		}
	}

}

fn deflate_block(C: &mut Compress, Job: &Job) -> io::Result<Vec<u8>> {

	C.reset();
	if !Job.dict.is_empty() {
		C.set_dictionary(&Job.dict).map_err(io::Error::other)?;
	}
	let Flush = if Job.last { FlushCompress::Finish } else { FlushCompress::Sync };
	let mut Out = Vec::with_capacity(Job.data.len() / 2 + 4096);
	let Start = C.total_in();
	loop {
		if Out.capacity() - Out.len() < 4096 {
			Out.reserve(Out.capacity().max(4096));
		}
		let Taken = (C.total_in() - Start) as usize;
		let status = C.compress_vec(&Job.data[Taken..], &mut Out, Flush).map_err(io::Error::other)?;
		let AllIn = (C.total_in() - Start) as usize == Job.data.len();
		match status {
			Status::StreamEnd => return Ok(Out),
			_ if !Job.last && AllIn && Out.len() < Out.capacity() => return Ok(Out),
			_ => {}
		}
	}

}

pub(crate) struct ParGz<W: Write>(ParDeflate<W>);

impl<W: Write> ParGz<W> {
	pub(crate) fn new(mut Out: W, Level: u32) -> io::Result<Self> {

		let Xfl = if Level >= 9 { 2 } else if Level <= 1 { 4 } else { 0 };
		Out.write_all(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, Xfl, 255])?;
		Ok(Self(ParDeflate::new(Out, Level)))

	}

	pub(crate) fn finish(self) -> io::Result<W> {

		let (mut Out, T) = self.0.finish()?;
		Out.write_all(&T.crc.to_le_bytes())?;
		Out.write_all(&(T.size as u32).to_le_bytes())?;
		Ok(Out)

	}
}

impl<W: Write> Write for ParGz<W> {
	fn write(&mut self, Buf: &[u8]) -> io::Result<usize> {
		self.0.write(Buf)
	}
	fn flush(&mut self) -> io::Result<()> {
		self.0.flush()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Read;

	fn sample(Len: usize) -> Vec<u8> {

		let Words = ["gökyüzü ", "ışıl ", "ışıl ", "deniz ", "kıyı ", "rüzgâr\n", "dalga "];
		let mut V = Vec::with_capacity(Len);
		let mut I = 0u32;
		while V.len() < Len / 2 {
			V.extend_from_slice(Words[I as usize % Words.len()].as_bytes());
			V.extend_from_slice(format!("{} ", I % 997).as_bytes());
			I += 1;
		}
		while V.len() < Len {
			V.push((I.wrapping_mul(2654435761) >> 13) as u8);
			I = I.wrapping_add(1);
		}
		V.truncate(Len);
		V

	}

	fn deflate_all(Data: &[u8], Level: u32, Chunk: usize) -> (Vec<u8>, Totals) {

		let mut W = ParDeflate::new(Vec::new(), Level);
		for Part in Data.chunks(Chunk.max(1)) {
			W.write_all(Part).unwrap();
		}
		W.finish().unwrap()

	}

	#[test]
	fn any_inflater_reads_the_blocks_as_one_stream() {
		for Len in [0, 1, 5_000, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK, 5 * BLOCK + 12_345] {
			let Data = sample(Len);
			for Level in [0, 1, 6, 9] {
				let (Packed, T) = deflate_all(&Data, Level, 7_919);
				let mut Got = Vec::new();
				flate2::read::DeflateDecoder::new(&Packed[..]).read_to_end(&mut Got).unwrap();
				assert!(Got == Data, "len {Len} level {Level}");
				assert_eq!((T.size, T.crc), (Len as u64, crc32fast::hash(&Data)), "len {Len} level {Level}");
			}
		}
	}

	#[test]
	fn the_blocks_lose_almost_nothing_against_one_encoder() {

		let Data = sample(8 * BLOCK);
		let (Par, _) = deflate_all(&Data, 6, 65_536);
		let mut One = flate2::write::DeflateEncoder::new(Vec::new(), Compression::new(6));
		One.write_all(&Data).unwrap();
		let One = One.finish().unwrap();
		assert!(Par.len() as f64 <= One.len() as f64 * 1.01 + 64.0, "{} vs {}", Par.len(), One.len());

	}

	#[test]
	fn a_gzip_file_reads_back_with_its_checksum() {

		let Data = sample(2 * BLOCK + 99);
		let mut Gz = ParGz::new(Vec::new(), 6).unwrap();
		Gz.write_all(&Data).unwrap();
		let File = Gz.finish().unwrap();
		let Flate = flate2::write::GzEncoder::new(Vec::new(), Compression::new(6));
		assert_eq!(File[..10], Flate.finish().unwrap()[..10]);
		let mut Got = Vec::new();
		flate2::read::GzDecoder::new(&File[..]).read_to_end(&mut Got).unwrap();
		assert!(Got == Data);

	}

	#[test]
	fn dropping_a_writer_half_way_stops_its_threads() {

		let mut W = ParDeflate::new(Vec::new(), 6);
		W.write_all(&sample(3 * BLOCK + 7)).unwrap();
		drop(W);

	}
}
