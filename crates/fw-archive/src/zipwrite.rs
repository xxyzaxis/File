use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::{CompressCtx, Item, timeconv};

const IN_MEMORY: u64 = if cfg!(test) { 64 << 10 } else { 64 << 20 };
const BUDGET: u64 = 512 << 20;

struct Packed {
	method: u16,
	crc: u32,
	size: u64,
	data: Vec<u8>,
}

struct Written {
	name: Vec<u8>,
	method: u16,
	crc: u32,
	size: u64,
	packed: u64,
	offset: u64,
	dos: (u16, u16),
	unix: Option<u32>,
	is_dir: bool,
	mode: u32,
}

fn dos_time(T: Option<SystemTime>) -> (u16, u16) {
	match T.and_then(timeconv::systemtime_to_local_fields) {
		Some((Y, Mo, D, H, Mi, S)) if Y >= 1980 => {
			let Y = (Y - 1980).min(127);
			((u16::from(H) << 11) | (u16::from(Mi) << 5) | (u16::from(S) / 2), (Y << 9) | (u16::from(Mo) << 5) | u16::from(D))
		}
		_ => (0, (1 << 5) | 1),
	}
}

fn unix_secs(T: Option<SystemTime>) -> Option<u32> {
	T?.duration_since(SystemTime::UNIX_EPOCH).ok().and_then(|D| u32::try_from(D.as_secs()).ok())
}

fn pack(item: &Item, Level: u32) -> Result<Packed> {

	let mut Raw = Vec::new();
	item.open()
		.and_then(|mut F| F.read_to_end(&mut Raw))
		.with_context(|| crate::tr::tr("Dosya okunamadı: {path}").replace("{path}", &item.path.display().to_string()))?;
	pack_bytes(Raw, if item.is_link() { 0 } else { Level })

}

fn pack_bytes(Raw: Vec<u8>, Level: u32) -> Result<Packed> {

	let Crc = crc32fast::hash(&Raw);
	let Size = Raw.len() as u64;
	if Level == 0 || Raw.is_empty() {
		return Ok(Packed { method: 0u16, crc: Crc, size: Size, data: Raw });
	}
	let mut Enc = DeflateEncoder::new(Vec::with_capacity(Raw.len() / 2 + 64), Compression::new(Level.min(9)));
	Enc.write_all(&Raw)?;
	let Data = Enc.finish()?;
	if Data.len() as u64 >= Size {
		Ok(Packed { method: 0u16, crc: Crc, size: Size, data: Raw })
	} else {
		Ok(Packed { method: 8u16, crc: Crc, size: Size, data: Data })
	}

}

struct Dispatch {
	next: usize,
	reserved: u64,
}

struct Pool<'a, T> {
	items: &'a [Item],
	work: &'a (dyn Fn(&Item) -> Result<T> + Sync),
	dispatch: Mutex<Dispatch>,
	room: Condvar,
	done: Mutex<BTreeMap<usize, Result<T>>>,
	ready: Condvar,
	stop: AtomicBool,
}

impl<'a, T> Pool<'a, T> {
	fn new(Items: &'a [Item], Work: &'a (dyn Fn(&Item) -> Result<T> + Sync)) -> Self {
		Pool {
			items: Items,
			work: Work,
			dispatch: Mutex::new(Dispatch { next: 0, reserved: 0 }),
			room: Condvar::new(),
			done: Mutex::new(BTreeMap::new()),
			ready: Condvar::new(),
			stop: AtomicBool::new(false),
		}
	}

	fn in_memory(&self, I: usize) -> bool {

		let It = &self.items[I];
		!It.is_dir && It.size <= IN_MEMORY

	}

	fn worker(&self) {
		loop {
			let I = {
				let mut D = self.dispatch.lock().unwrap();
				loop {
					if self.stop.load(Ordering::Relaxed) {
						return;
					}
					while D.next < self.items.len() && !self.in_memory(D.next) {
						D.next += 1;
					}
					if D.next >= self.items.len() {
						return;
					}
					let Need = self.items[D.next].size.max(1) * 2;
					if D.reserved == 0 || D.reserved + Need <= BUDGET {
						D.reserved += Need;
						D.next += 1;
						break D.next - 1;
					}
					D = self.room.wait(D).unwrap();
				}
			};
			let R = (self.work)(&self.items[I]);
			self.done.lock().unwrap().insert(I, R);
			self.ready.notify_all();
		}
	}

	fn release(&self, I: usize) {

		let Need = self.items[I].size.max(1) * 2;
		let mut D = self.dispatch.lock().unwrap();
		D.reserved = D.reserved.saturating_sub(Need);
		drop(D);
		self.room.notify_all();

	}

	fn take(&self, I: usize, Cancelled: &dyn Fn() -> bool) -> Option<Result<T>> {
		wait_for(&self.done, &self.ready, I, Cancelled)
	}
}

fn wait_for<T>(Done: &Mutex<BTreeMap<usize, Result<T>>>, Ready: &Condvar, I: usize, Cancelled: &dyn Fn() -> bool) -> Option<Result<T>> {

	let mut Done = Done.lock().unwrap();
	loop {
		if let Some(R) = Done.remove(&I) {
			return Some(R);
		}
		if Cancelled() {
			return None;
		}
		Done = Ready.wait_timeout(Done, std::time::Duration::from_millis(25)).unwrap().0;
	}

}

struct Out<W: Write + Seek> {
	w: W,
	pos: u64,
}

impl<W: Write + Seek> Out<W> {
	fn put(&mut self, B: &[u8]) -> io::Result<()> {

		self.w.write_all(B)?;
		self.pos += B.len() as u64;
		Ok(())

	}
}

#[derive(Default)]
struct Le(Vec<u8>);

impl Le {
	fn u16(&mut self, V: u16) -> &mut Self {

		self.0.extend_from_slice(&V.to_le_bytes());
		self

	}
	fn u32(&mut self, V: u32) -> &mut Self {

		self.0.extend_from_slice(&V.to_le_bytes());
		self

	}
	fn u64(&mut self, V: u64) -> &mut Self {

		self.0.extend_from_slice(&V.to_le_bytes());
		self

	}
	fn bytes(&mut self, V: &[u8]) -> &mut Self {

		self.0.extend_from_slice(V);
		self

	}
}

fn ut_extra(Unix: Option<u32>) -> Vec<u8> {
	match Unix {
		Some(T) => {
			let mut E = Le::default();
			E.u16(0x5455).u16(5).bytes(&[1]).u32(T);
			E.0
		}
		None => Vec::new(),
	}
}

fn local_header(W: &Written, Zip64: bool) -> Vec<u8> {

	let mut Extra = ut_extra(W.unix);
	let (S32, P32) = if Zip64 {
		let mut Z = Le::default();
		Z.u16(1).u16(16).u64(W.size).u64(W.packed);
		Extra.extend_from_slice(&Z.0);
		(0xFFFF_FFFFu64 as u32, 0xFFFF_FFFFu64 as u32)
	} else {
		(W.size as u32, W.packed as u32)
	};
	let mut H = Le::default();
	H.u32(0x0403_4b50)
		.u16(if Zip64 { 45 } else { 20 })
		.u16(1 << 11)
		.u16(W.method)
		.u16(W.dos.0)
		.u16(W.dos.1)
		.u32(W.crc)
		.u32(P32)
		.u32(S32)
		.u16(W.name.len() as u16)
		.u16(Extra.len() as u16)
		.bytes(&W.name)
		.bytes(&Extra);
	H.0

}

fn central_entry(W: &Written, Force64: bool) -> Vec<u8> {

	let mut Z = Le::default();
	let BigSize = Force64 || W.size >= 0xFFFF_FFFFu64;
	let BigPacked = Force64 || W.packed >= 0xFFFF_FFFFu64;
	let BigOff = Force64 || W.offset >= 0xFFFF_FFFFu64;
	if BigSize {
		Z.u64(W.size);
	}
	if BigPacked {
		Z.u64(W.packed);
	}
	if BigOff {
		Z.u64(W.offset);
	}
	let mut Extra = ut_extra(W.unix);
	let Zip64 = !Z.0.is_empty();
	if Zip64 {
		let mut X = Le::default();
		X.u16(1).u16(Z.0.len() as u16).bytes(&Z.0);
		Extra.extend_from_slice(&X.0);
	}
	let Pick = |Big: bool, V: u64| if Big { 0xFFFF_FFFFu64 as u32 } else { V as u32 };
	let mut H = Le::default();
	H.u32(0x0201_4b50)
		.u16(if W.mode != 0 { 3 << 8 } else { 0 } | 45)
		.u16(if Zip64 { 45 } else { 20 })
		.u16(1 << 11)
		.u16(W.method)
		.u16(W.dos.0)
		.u16(W.dos.1)
		.u32(W.crc)
		.u32(Pick(BigPacked, W.packed))
		.u32(Pick(BigSize, W.size))
		.u16(W.name.len() as u16)
		.u16(Extra.len() as u16)
		.u16(0)
		.u16(0)
		.u16(0)
		.u32((W.mode << 16) | if W.is_dir { 0x10 } else { 0x20 })
		.u32(Pick(BigOff, W.offset))
		.bytes(&W.name)
		.bytes(&Extra);
	H.0

}

pub(crate) fn write(Items: &[Item], Part: &mut crate::Part, Level: u32, Ctx: &mut CompressCtx, Force64: bool) -> Result<()> {

	let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(1, 32);
	let PackOne = |item: &Item| pack(item, Level);
	let Pool = Pool::new(Items, &PackOne);
	let Shown = Part.path().display().to_string();
	let mut Out = Out { w: BufWriter::with_capacity(1 << 20, Part), pos: 0 };
	let mut Written: Vec<Written> = Vec::with_capacity(Items.len());
	let Res = std::thread::scope(|S| -> Result<()> {
		for _ in 0..Threads {
			S.spawn(|| Pool.worker());
		}
		let R = (|| -> Result<()> {
			for (I, item) in Items.iter().enumerate() {
				if (Ctx.cancelled)() {
					Ctx.was_cancelled = true;
					bail!("iptal");
				}
				let Name = if item.is_dir { format!("{}/", item.name.trim_end_matches('/')) } else { item.name.clone() };
				let mut W = Written {
					name: Name.into_bytes(),
					method: 0u16,
					crc: 0,
					size: 0,
					packed: 0,
					offset: Out.pos,
					dos: dos_time(item.mtime),
					unix: unix_secs(item.mtime),
					is_dir: item.is_dir,
					mode: item.mode,
				};
				Ctx.current = item.name.clone();
				if item.is_dir {
					Out.put(&local_header(&W, Force64))?;
				} else if Pool.in_memory(I) {
					let Some(P) = Pool.take(I, Ctx.cancelled) else {
						Ctx.was_cancelled = true;
						bail!("iptal");
					};
					let P = P?;
					(W.method, W.crc, W.size, W.packed) = (P.method, P.crc, P.size, P.data.len() as u64);
					let Zip64 = Force64 || W.size >= 0xFFFF_FFFFu64 || W.packed >= 0xFFFF_FFFFu64;
					Out.put(&local_header(&W, Zip64))?;
					Out.put(&P.data).with_context(|| crate::tr::tr("Yazılamadı: {path}").replace("{path}", &Shown))?;
					drop(P);
					Pool.release(I);
					Ctx.done += W.size;
				} else {
					let mut Src = File::open(&item.path).with_context(|| crate::tr::tr("Dosya açılamadı: {path}").replace("{path}", &item.path.display().to_string()))?;
					stream_big(&mut Out, &mut W, &mut Src, &item.path.display().to_string(), Level, Ctx)?;
				}
				Ctx.emit(false);
				Written.push(W);
			}
			Ok(())
		})();
		Pool.stop.store(true, Ordering::Relaxed);
		Pool.room.notify_all();
		R
	});
	Res?;
	central(&mut Out, &Written, Force64)

}

pub(crate) fn write_stream(S: &mut crate::convert::Stream, Part: &mut crate::Part, Level: u32, Ctx: &mut CompressCtx) -> Result<()> {

	let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(1, 32);
	let (Jobs, Inbox) = std::sync::mpsc::channel::<(usize, Vec<u8>)>();
	let Inbox = Mutex::new(Inbox);
	let Done = Mutex::new(BTreeMap::new());
	let Ready = Condvar::new();
	let Stop = AtomicBool::new(false);
	let Shown = Part.path().display().to_string();
	let mut Out = Out { w: BufWriter::with_capacity(1 << 20, Part), pos: 0 };
	let mut Q = Queue { waiting: VecDeque::new(), held: 0, written: Vec::new() };
	std::thread::scope(|Sc| -> Result<()> {
		for _ in 0..Threads {
			Sc.spawn(|| loop {
				let Job = Inbox.lock().unwrap().recv();
				let Ok((I, Raw)) = Job else { return };
				if Stop.load(Ordering::Relaxed) {
					return;
				}
				let R = pack_bytes(Raw, Level);
				Done.lock().unwrap().insert(I, R);
				Ready.notify_all();
			});
		}
		let Jobs = Jobs;
		let R = (|| -> Result<()> {
			let mut Next = 0usize;
			loop {
				while Q.put(&mut Out, &Done, &Ready, &Shown, Ctx, false)? {}
				let Some(M) = S.next_member()? else { break };
				let T = Some(M.mtime.unwrap_or_else(SystemTime::now));
				let Name = if M.is_dir { format!("{}/", M.name) } else { M.name.clone() };
				let mut W = Written { name: Name.into_bytes(), method: 0u16, crc: 0, size: 0, packed: 0, offset: 0, dos: dos_time(T), unix: unix_secs(T), is_dir: M.is_dir, mode: 0 };
				if M.is_dir {
					Q.waiting.push_back((W, None));
				} else if M.size <= IN_MEMORY {
					let mut Raw = Vec::with_capacity(M.size as usize);
					S.read_to_end(&mut Raw)?;
					let Need = M.size.max(1) * 2;
					while Q.held > 0 && Q.held + Need > BUDGET {
						Q.put(&mut Out, &Done, &Ready, &Shown, Ctx, true)?;
					}
					Jobs.send((Next, Raw)).map_err(|E| io::Error::other(E.to_string()))?;
					Q.held += Need;
					Q.waiting.push_back((W, Some((Next, Need))));
					Next += 1;
				} else {
					while Q.put(&mut Out, &Done, &Ready, &Shown, Ctx, true)? {}
					W.offset = Out.pos;
					stream_big(&mut Out, &mut W, S, &M.name, Level, Ctx)?;
					Q.written.push(W);
				}
			}
			while Q.put(&mut Out, &Done, &Ready, &Shown, Ctx, true)? {}
			Ok(())
		})();
		Stop.store(true, Ordering::Relaxed);
		drop(Jobs);
		R
	})?;
	central(&mut Out, &Q.written, false)

}

struct Queue {
	waiting: VecDeque<(Written, Option<(usize, u64)>)>,
	held: u64,
	written: Vec<Written>,
}

impl Queue {
	fn put<W: Write + Seek>(
		&mut self,
		Out: &mut Out<W>,
		Done: &Mutex<BTreeMap<usize, Result<Packed>>>,
		Ready: &Condvar,
		Shown: &str,
		Ctx: &mut CompressCtx,
		Wait: bool,
	) -> Result<bool> {

		let Some(Job) = self.waiting.front().map(|(_, Job)| *Job) else { return Ok(false) };
		let Packed = match Job {
			None => None,
			Some((I, _)) if !Wait && !Done.lock().unwrap().contains_key(&I) => return Ok(false),
			Some((I, Need)) => {
				let Some(P) = wait_for(Done, Ready, I, Ctx.cancelled) else {
					Ctx.was_cancelled = true;
					bail!("iptal");
				};
				self.held -= Need;
				Some(P?)
			}
		};
		let (mut W, _) = self.waiting.pop_front().unwrap();
		W.offset = Out.pos;
		match Packed {
			None => Out.put(&local_header(&W, false))?,
			Some(P) => {
				(W.method, W.crc, W.size, W.packed) = (P.method, P.crc, P.size, P.data.len() as u64);
				Out.put(&local_header(&W, W.size >= 0xFFFF_FFFFu64 || W.packed >= 0xFFFF_FFFFu64))?;
				Out.put(&P.data).with_context(|| crate::tr::tr("Yazılamadı: {path}").replace("{path}", Shown))?;
			}
		}
		self.written.push(W);
		Ok(true)

	}
}

fn central<W: Write + Seek>(Out: &mut Out<W>, Written: &[Written], Force64: bool) -> Result<()> {

	let CdStart = Out.pos;
	for W in Written {
		Out.put(&central_entry(W, Force64))?;
	}
	let CdSize = Out.pos - CdStart;
	let N = Written.len() as u64;
	if Force64 || N >= 0xFFFF || CdStart >= 0xFFFF_FFFFu64 || CdSize >= 0xFFFF_FFFFu64 {
		let Z64 = Out.pos;
		let mut E = Le::default();
		E.u32(0x0606_4b50).u64(44).u16(45).u16(45).u32(0).u32(0).u64(N).u64(N).u64(CdSize).u64(CdStart);
		E.u32(0x0706_4b50).u32(0).u64(Z64).u32(1);
		Out.put(&E.0)?;
	}
	let mut E = Le::default();
	let C16 = |V: u64| if Force64 || V >= 0xFFFF { 0xFFFF } else { V as u16 };
	let C32 = |V: u64| if Force64 || V >= 0xFFFF_FFFFu64 { 0xFFFF_FFFFu64 as u32 } else { V as u32 };
	E.u32(0x0605_4b50).u16(0).u16(0).u16(C16(N)).u16(C16(N)).u32(C32(CdSize)).u32(C32(CdStart)).u16(0);
	Out.put(&E.0)?;
	Out.w.flush()?;
	Ok(())

}

fn stream_big<W: Write + Seek>(Out: &mut Out<W>, W: &mut Written, Src: &mut dyn Read, Shown: &str, Level: u32, Ctx: &mut CompressCtx) -> Result<()> {

	W.method = if Level == 0 { 0u16 } else { 8u16 };
	let Header = local_header(W, true);
	Out.put(&Header)?;
	let DataStart = Out.pos;
	let mut Crc = crc32fast::Hasher::new();
	let mut Buf = vec![0u8; 1 << 20];
	let mut Size = 0u64;
	let mut Feed = |Sink: &mut dyn Write| -> Result<()> {
		loop {
			if (Ctx.cancelled)() {
				Ctx.was_cancelled = true;
				bail!("iptal");
			}
			let K = Src.read(&mut Buf).with_context(|| crate::tr::tr("Okunamadı: {path}").replace("{path}", Shown))?;
			if K == 0 {
				return Ok(());
			}
			Crc.update(&Buf[..K]);
			Sink.write_all(&Buf[..K])?;
			Size += K as u64;
			Ctx.done += K as u64;
			Ctx.emit(false);
		}
	};
	if Level == 0 {
		Feed(&mut Out.w)?;
	} else {
		let mut Enc = crate::pardeflate::ParDeflate::new(&mut Out.w, Level);
		Feed(&mut Enc)?;
		Enc.finish()?;
	}
	Out.w.flush()?;
	let End = Out.w.seek(SeekFrom::Current(0))?;
	Out.pos = End;
	(W.crc, W.size, W.packed) = (Crc.finalize(), Size, End - DataStart);
	let Patched = local_header(W, true);
	debug_assert_eq!(Patched.len(), Header.len());
	Out.w.seek(SeekFrom::Start(W.offset))?;
	Out.w.write_all(&Patched)?;
	Out.w.seek(SeekFrom::Start(End))?;
	Ok(())

}

pub(crate) fn write_aes(Items: &[Item], Part: &mut crate::Part, Level: u32, Password: &str, Ctx: &mut CompressCtx) -> Result<()> {

	let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(1, 32);
	let SealOne = |item: &Item| seal(item, Level, Password);
	let Pool = Pool::new(Items, &SealOne);
	let mut Zw = zip::ZipWriter::new(BufWriter::with_capacity(crate::CHUNK, Part));
	std::thread::scope(|S| -> Result<()> {
		for _ in 0..Threads {
			S.spawn(|| Pool.worker());
		}
		let R = (|| -> Result<()> {
			for (I, item) in Items.iter().enumerate() {
				if !Pool.in_memory(I) {
					crate::zip_put(&mut Zw, item, Level, Some(Password), Ctx)?;
					continue;
				}
				if (Ctx.cancelled)() {
					Ctx.was_cancelled = true;
					bail!("iptal");
				}
				Ctx.current = item.name.clone();
				let Some(Sealed) = Pool.take(I, Ctx.cancelled) else {
					Ctx.was_cancelled = true;
					bail!("iptal");
				};
				let (One, Size) = Sealed?;
				Zw.merge_archive(zip::ZipArchive::new(io::Cursor::new(One))?)?;
				Pool.release(I);
				Ctx.done += Size;
				Ctx.emit(false);
			}
			Ok(())
		})();
		Pool.stop.store(true, Ordering::Relaxed);
		Pool.room.notify_all();
		R
	})?;
	Zw.finish()?.flush()?;
	Ok(())

}

fn seal(item: &Item, Level: u32, Password: &str) -> Result<(Vec<u8>, u64)> {

	let Src = item.open().with_context(|| crate::tr::tr("Dosya açılamadı: {path}").replace("{path}", &item.path.display().to_string()))?;
	let mut Zw = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
	Zw.start_file(item.name.clone(), crate::zip_options(item, Level).with_aes_encryption(zip::AesMode::Aes256, Password))?;
	let N = io::copy(&mut io::BufReader::with_capacity(crate::CHUNK, Src), &mut Zw).with_context(|| format!("Eklenemedi: {}", item.path.display()))?;
	Ok((Zw.finish()?.into_inner(), N))

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;
	use std::path::{Path, PathBuf};

	fn tree(Root: &Path) {

		let _ = fs::remove_dir_all(Root);
		fs::create_dir_all(Root.join("alt klasör/boş")).unwrap();
		fs::write(Root.join("şiir.txt"), "Gökyüzü ışıl ışıl
".repeat(500)).unwrap();
		fs::write(Root.join("boş.dat"), b"").unwrap();
		let Rnd: Vec<u8> = (0..300_000u32).map(|I| (I.wrapping_mul(2654435761) >> 13) as u8).collect();
		fs::write(Root.join("alt klasör/büyük-rastgele.bin"), &Rnd).unwrap();
		for I in 0..200 {
			fs::write(Root.join(format!("alt klasör/f{I:03}.txt")), format!("satır {I}
").repeat(I + 1)).unwrap();
		}

	}

	fn items(Root: &Path) -> Vec<Item> {
		super::super::collect(&[Root.to_path_buf()], &[]).unwrap()
	}

	fn ctx<'a>(P: &'a mut dyn FnMut(super::super::Progress), C: &'a dyn Fn() -> bool) -> CompressCtx<'a> {
		CompressCtx { progress: P, cancelled: C, done: 0, total: 0, last_emit: 0, was_cancelled: false, current: String::new() }
	}

	fn write_at(Items: &[Item], Arch: &Path, Level: u32, Cx: &mut CompressCtx, Force64: bool) -> Result<()> {
		write(Items, &mut crate::Part::One(crate::create_part(Arch).unwrap(), Arch.to_path_buf()), Level, Cx, Force64)
	}

	fn check(Arch: &Path, Root: &Path) {

		let mut Za = zip::ZipArchive::new(fs::File::open(Arch).unwrap()).unwrap();
		let Base = Root.file_name().unwrap().to_string_lossy().into_owned();
		let mut Files = 0;
		for I in 0..Za.len() {
			let mut F = Za.by_index(I).unwrap();
			let Name = F.name().unwrap().to_string();
			let OnDisk = Root.parent().unwrap().join(Name.trim_end_matches('/'));
			if F.is_dir() {
				assert!(OnDisk.is_dir(), "{Name}");
				continue;
			}
			let mut Got = Vec::new();
			F.read_to_end(&mut Got).unwrap();
			assert_eq!(Got, fs::read(&OnDisk).unwrap(), "{Name}");
			assert!(Name.starts_with(&Base));
			Files += 1;
		}
		assert_eq!(Files, 203);
		let Out = Arch.with_extension("out");
		let _ = fs::remove_dir_all(&Out);
		super::super::extract(Arch, &Out, &mut |_| {}, &|| false).unwrap();
		let A = Out.join(&Base).join("alt klasör/büyük-rastgele.bin");
		assert_eq!(fs::read(A).unwrap(), fs::read(Root.join("alt klasör/büyük-rastgele.bin")).unwrap());
		assert!(Out.join(&Base).join("alt klasör/boş").is_dir());
		let _ = fs::remove_dir_all(&Out);

	}

	fn base(Tag: &str) -> PathBuf {

		let B = std::env::temp_dir().join(format!("fw-zipwrite-{Tag}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&B);
		fs::create_dir_all(&B).unwrap();
		B

	}

	#[test]
	fn writes_a_zip_both_readers_accept() {

		let B = base("plain");
		let Root = B.join("kaynak");
		tree(&Root);
		for Level in [0, 1, 6, 9] {
			let Arch = B.join(format!("a{Level}.zip"));
			let (mut P, C) = (|_| {}, || false);
			write_at(&items(&Root), &Arch, Level, &mut ctx(&mut P, &C), false).unwrap();
			check(&Arch, &Root);
		}
		let _ = fs::remove_dir_all(&B);

	}

	#[test]
	fn zip64_records_are_readable() {

		let B = base("z64");
		let Root = B.join("kaynak");
		tree(&Root);
		let Arch = B.join("z64.zip");
		let (mut P, C) = (|_| {}, || false);
		write_at(&items(&Root), &Arch, 6, &mut ctx(&mut P, &C), true).unwrap();
		check(&Arch, &Root);
		let _ = fs::remove_dir_all(&B);

	}

	#[test]
	fn cancel_stops_cleanly() {

		let B = base("cancel");
		let Root = B.join("kaynak");
		tree(&Root);
		let Arch = B.join("c.zip");
		let N = std::cell::Cell::new(0);
		let (mut P, C) = (|_| {}, || {
			N.set(N.get() + 1);
			N.get() > 20
		});
		let mut Cx = ctx(&mut P, &C);
		assert!(write_at(&items(&Root), &Arch, 6, &mut Cx, false).is_err());
		assert!(Cx.was_cancelled);
		let _ = fs::remove_dir_all(&B);

	}

	fn write_aes_at(Items: &[Item], Arch: &Path, Level: u32, Cx: &mut CompressCtx) -> Result<()> {
		write_aes(Items, &mut crate::Part::One(crate::create_part(Arch).unwrap(), Arch.to_path_buf()), Level, "gizli şifre ✓", Cx)
	}

	fn write_aes_alone(Items: &[Item], Arch: &Path, Level: u32) {

		let (mut P, C) = (|_| {}, || false);
		let mut Cx = ctx(&mut P, &C);
		let mut Zw = zip::ZipWriter::new(BufWriter::new(fs::File::create(Arch).unwrap()));
		for item in Items {
			crate::zip_put(&mut Zw, item, Level, Some("gizli şifre ✓"), &mut Cx).unwrap();
		}
		Zw.finish().unwrap().flush().unwrap();

	}

	#[test]
	fn aes_is_what_the_zip_crate_writes_alone() {

		let B = base("aes-same");
		let Root = B.join("kaynak");
		tree(&Root);
		let Rnd: Vec<u8> = (0..100_000u32).map(|I| (I.wrapping_mul(2246822519).rotate_left(13) >> 7) as u8).collect();
		fs::write(Root.join("rastgele küçük.bin"), &Rnd[..40_000]).unwrap();
		fs::write(Root.join("zz büyük.bin"), &Rnd).unwrap();
		let items = items(&Root);
		let Z = items.iter().position(|I| I.name.ends_with("zz büyük.bin")).unwrap();
		assert!(!items[Z - 1].is_dir && !items[Z + 1].is_dir);
		for Level in [0, 5, 9] {
			let (Ours, Alone) = (B.join(format!("p{Level}.zip")), B.join(format!("s{Level}.zip")));
			let (mut P, C) = (|_| {}, || false);
			write_aes_at(&items, &Ours, Level, &mut ctx(&mut P, &C)).unwrap();
			write_aes_alone(&items, &Alone, Level);
			let (X, Y) = (fs::read(&Ours).unwrap(), fs::read(&Alone).unwrap());
			assert_eq!(X.len(), Y.len(), "level {Level}");
			let mut Zx = zip::ZipArchive::new(io::Cursor::new(&X)).unwrap();
			let mut Zy = zip::ZipArchive::new(io::Cursor::new(&Y)).unwrap();
			assert_eq!(Zx.len(), items.len());
			let (mut Mx, mut My) = (X.clone(), Y.clone());
			let mut Salts = std::collections::HashSet::new();
			for I in 0..Zx.len() {
				let (Fx, Fy) = (Zx.by_index_raw(I).unwrap(), Zy.by_index_raw(I).unwrap());
				let At = |F: &zip::read::ZipFile<_>| (F.name_raw().to_vec(), F.header_start(), F.data_start(), F.compressed_size());
				assert_eq!(At(&Fx), At(&Fy), "level {Level}, #{I}");
				let (S, N) = (Fx.data_start().unwrap() as usize, Fx.compressed_size() as usize);
				if Fx.encrypted() {
					assert!(Salts.insert(X[S..S + 16].to_vec()), "level {Level}: salt used twice");
					assert_ne!(X[S..S + 16], Y[S..S + 16]);
				}
				Mx[S..S + N].fill(0);
				My[S..S + N].fill(0);
			}
			assert_eq!(Salts.len(), 205, "level {Level}");
			let First = Mx.iter().zip(&My).position(|(A, B)| A != B);
			assert_eq!(First, None, "level {Level}: headers differ");
		}
		let _ = fs::remove_dir_all(&B);

	}

	#[test]
	fn aes_reads_back_with_both_readers() {

		use zip::HasZipMetadata;
		let B = base("aes-read");
		let Root = B.join("kaynak");
		tree(&Root);
		let items = items(&Root);
		let (Arch, Plain) = (B.join("p.zip"), B.join("a.zip"));
		let (mut P, C) = (|_| {}, || false);
		write_aes_at(&items, &Arch, 5, &mut ctx(&mut P, &C)).unwrap();
		write_at(&items, &Plain, 5, &mut ctx(&mut P, &C), false).unwrap();
		let Names = |A: &Path| {
			let mut Z = zip::ZipArchive::new(fs::File::open(A).unwrap()).unwrap();
			(0..Z.len()).map(|I| Z.by_index_raw(I).unwrap().name().unwrap().to_string()).collect::<Vec<_>>()
		};
		assert_eq!(Names(&Arch), Names(&Plain));

		let mut Za = zip::ZipArchive::new(fs::File::open(&Arch).unwrap()).unwrap();
		let mut Files = 0;
		for I in 0..Za.len() {
			let mut F = Za.by_index_decrypt(I, "gizli şifre ✓".as_bytes()).unwrap();
			let Name = F.name().unwrap().to_string();
			let OnDisk = Root.parent().unwrap().join(Name.trim_end_matches('/'));
			if F.is_dir() {
				assert!(OnDisk.is_dir(), "{Name}");
				continue;
			}
			assert_eq!(F.get_metadata().aes_settings().map(|A| A.0), Some(zip::AesMode::Aes256), "{Name}");
			let mut Got = Vec::new();
			F.read_to_end(&mut Got).unwrap();
			assert_eq!(Got, fs::read(&OnDisk).unwrap(), "{Name}");
			Files += 1;
		}
		assert_eq!(Files, 203);
		for I in 0..Za.len() {
			if let Ok(mut F) = Za.by_index_decrypt(I, "gizli şifre".as_bytes()) {
				assert!(F.is_dir() || F.read_to_end(&mut Vec::new()).is_err(), "#{I}");
			}
		}

		let Opts = |P: &str| crate::Options { password: Some(P.into()), ..Default::default() };
		let E = crate::check_password(&Arch, &Opts("gizli şifre")).unwrap_err();
		assert_eq!(E.downcast_ref::<crate::PasswordError>(), Some(&crate::PasswordError::Wrong));
		let Out = B.join("out");
		assert!(crate::extract_with(&Arch, &Out, &Opts("gizli şifre"), &mut |_| {}, &|| false).is_err());
		crate::check_password(&Arch, &Opts("gizli şifre ✓")).unwrap();
		let Listed = crate::list_with(&Arch, &Opts("gizli şifre ✓")).unwrap();
		assert_eq!(Listed.len(), items.len());
		assert!(Listed.iter().all(|E| E.encrypted != E.is_dir), "{Listed:?}");
		let St = crate::extract_with(&Arch, &Out, &Opts("gizli şifre ✓"), &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.files, 203);
		for item in items.iter().filter(|I| !I.is_dir) {
			assert_eq!(fs::read(Out.join(&item.name)).unwrap(), fs::read(&item.path).unwrap(), "{}", item.name);
		}
		assert!(Out.join("kaynak/alt klasör/boş").is_dir());
		let _ = fs::remove_dir_all(&B);

	}

	#[test]
	fn aes_cancel_stops_cleanly() {

		let B = base("aes-cancel");
		let Root = B.join("kaynak");
		tree(&Root);
		let Arch = B.join("c.zip");
		let N = std::cell::Cell::new(0);
		let (mut P, C) = (|_| {}, || {
			N.set(N.get() + 1);
			N.get() > 20
		});
		let mut Cx = ctx(&mut P, &C);
		assert!(write_aes_at(&items(&Root), &Arch, 6, &mut Cx).is_err());
		assert!(Cx.was_cancelled);
		let _ = fs::remove_dir_all(&B);

	}

	#[test]
	#[ignore = "writes a 4 GiB archive"]
	fn aes_zip64_past_4_gib() {

		let B = base("aes-z64");
		let Root = B.join("kaynak");
		fs::create_dir_all(Root.join("sonra")).unwrap();
		let Big = (4u64 << 30) + 12_345;
		fs::File::create(Root.join("büyük.bin")).unwrap().set_len(Big).unwrap();
		for I in 0..20 {
			fs::write(Root.join(format!("sonra/f{I:02}.txt")), format!("satır {I}\n").repeat(I + 1)).unwrap();
		}
		let items = items(&Root);
		let Arch = B.join("z64.zip");
		let (mut P, C) = (|_| {}, || false);
		write_aes_at(&items, &Arch, 0, &mut ctx(&mut P, &C)).unwrap();
		assert!(fs::metadata(&Arch).unwrap().len() > 4 << 30);

		let mut Za = zip::ZipArchive::new(fs::File::open(&Arch).unwrap()).unwrap();
		assert_eq!(Za.len(), items.len());
		for item in items.iter().filter(|I| !I.is_dir) {
			let mut F = Za.by_name_decrypt(&item.name, "gizli şifre ✓".as_bytes()).unwrap();
			if item.size == Big {
				assert_eq!(F.size(), Big);
				assert_eq!(io::copy(&mut F, &mut io::sink()).unwrap(), Big);
			} else {
				assert!(F.header_start() > 4 << 30, "{}", item.name);
				let mut Got = Vec::new();
				F.read_to_end(&mut Got).unwrap();
				assert_eq!(Got, fs::read(&item.path).unwrap(), "{}", item.name);
			}
		}
		let Opts = crate::Options { password: Some("gizli şifre ✓".into()), only: vec!["kaynak/sonra".into()], ..Default::default() };
		let Out = B.join("out");
		let St = crate::extract_with(&Arch, &Out, &Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.files, 20);
		for item in items.iter().filter(|I| !I.is_dir && I.size != Big) {
			assert_eq!(fs::read(Out.join(&item.name)).unwrap(), fs::read(&item.path).unwrap(), "{}", item.name);
		}
		let _ = fs::remove_dir_all(&B);

	}
}
