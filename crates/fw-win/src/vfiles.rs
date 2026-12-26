use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::System::Com::{
	DVASPECT_CONTENT, FORMATETC, IDataObject, IStream, STATFLAG_NONAME, STATSTG, STGM_CREATE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE, STGMEDIUM, STREAM_SEEK_SET,
	TYMED_HGLOBAL, TYMED_ISTORAGE, TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY, OleGetClipboard, OleInitialize, OleUninitialize, ReleaseStgMedium};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP, IDataObjectAsyncCapability};
use windows::core::{Interface, w};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
	pub name: String,
	pub is_dir: bool,
	pub size: Option<u64>,
	pub modified: Option<u64>,
}

pub fn parse_group(Bytes: &[u8]) -> Vec<Item> {
	parse_group_as(Bytes, 592usize, |d| {
		let Name: Vec<u16> = d[72..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
		String::from_utf16_lossy(&Name)
	})
}

pub fn parse_group_ansi(Bytes: &[u8]) -> Vec<Item> {
	parse_group_as(Bytes, 332usize, |d| {
		let Name = &d[72..];
		let Name = &Name[..Name.iter().position(|b| *b == 0).unwrap_or(Name.len())];
		decode_ansi(Name)
	})
}

fn decode_ansi(Raw: &[u8]) -> String {

	if Raw.is_ascii() {
		return String::from_utf8_lossy(Raw).into_owned();
	}
	unsafe {
		let n = MultiByteToWideChar(0, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), Raw, None);
		if n <= 0 {
			return String::from_utf8_lossy(Raw).into_owned();
		}
		let mut Out = vec![0u16; n as usize];
		let n = MultiByteToWideChar(0, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), Raw, Some(&mut Out));
		if n <= 0 { String::from_utf8_lossy(Raw).into_owned() } else { String::from_utf16_lossy(&Out[..n as usize]) }
	}

}

fn parse_group_as(Bytes: &[u8], Descriptor: usize, Name: impl Fn(&[u8]) -> String) -> Vec<Item> {

	let Some(Count) = Bytes.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return Vec::new() };
	let mut Out = Vec::new();
	for I in 0..Count {
		let Some(d) = Bytes.get(4 + I * Descriptor..4 + (I + 1) * Descriptor) else { break };
		let At = |O: usize| u32::from_le_bytes([d[O], d[O + 1], d[O + 2], d[O + 3]]);
		let Flags = At(0);
		let Attributes = if Flags & 0x4u32 != 0 { At(36) } else { 0 };
		Out.push(Item {
			name: Name(d),
			is_dir: Attributes & 0x10u32 != 0,
			size: (Flags & 0x40u32 != 0).then(|| (u64::from(At(64)) << 32) | u64::from(At(68))),
			modified: (Flags & 0x20u32 != 0).then(|| (u64::from(At(60)) << 32) | u64::from(At(56))).filter(|T| *T != 0),
		});
	}
	Out

}

fn is_device_name(Stem: &str) -> bool {
	fw_core::rename::is_device_name(Stem)
}

pub fn safe_rel(Name: &str) -> Option<PathBuf> {

	let mut Out = PathBuf::new();
	for Part in Name.split(['\\', '/']) {
		if Part.trim() == ".." {
			return None;
		}
		let Clean: String = Part.chars().map(|c| if c < ' ' || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
		let Clean = Clean.trim_end_matches([' ', '.']);
		if Clean.is_empty() {
			continue;
		}
		if is_device_name(Clean.split('.').next().unwrap_or("")) {
			Out.push(format!("_{Clean}"));
		} else {
			Out.push(Clean);
		}
	}
	(!Out.as_os_str().is_empty()).then_some(Out)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
	KeepBoth,
	Skip,
	Replace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
	pub index: usize,
	pub path: PathBuf,
	pub is_dir: bool,
	pub size: Option<u64>,
	pub modified: Option<u64>,
	pub replace: bool,
}

fn free_name(Name: &str, Folder: bool, Dest: &Path, Taken: &dyn Fn(&Path) -> bool, Used: &HashSet<String>) -> String {

	let Free = |n: &str| !Used.contains(&n.to_lowercase()) && !Taken(&Dest.join(n));
	if Free(Name) {
		return Name.to_string();
	}
	(2u32..10_000)
		.map(|I| if Folder { format!("{Name} ({I})") } else { fw_core::organize::plan::numbered_name(Name, I) })
		.find(|n| Free(n))
		.unwrap_or_else(|| Name.to_string())

}

pub fn plan(Items: &[Item], Dest: &Path, Taken: &dyn Fn(&Path) -> bool) -> (Vec<Planned>, Vec<PathBuf>) {
	plan_with(Items, Dest, Taken, Clash::KeepBoth)
}

pub fn plan_with(Items: &[Item], Dest: &Path, Taken: &dyn Fn(&Path) -> bool, Clash: Clash) -> (Vec<Planned>, Vec<PathBuf>) {

	let mut Folders: HashMap<String, Option<String>> = HashMap::new();
	let mut Used: HashSet<String> = HashSet::new();
	let (mut Out, mut Tops) = (Vec::new(), Vec::new());
	let Parents: HashSet<String> = Items
		.iter()
		.filter_map(|I| safe_rel(&I.name))
		.flat_map(|Rel| Rel.ancestors().skip(1).map(|P| P.to_string_lossy().to_lowercase()).collect::<Vec<_>>())
		.collect();
	for (Index, Item) in Items.iter().enumerate() {
		let Some(Rel) = safe_rel(&Item.name) else { continue };
		let IsDir = Item.is_dir || Parents.contains(&Rel.to_string_lossy().to_lowercase());
		let mut Parts: Vec<String> = Rel.iter().map(|P| P.to_string_lossy().into_owned()).collect();
		let First = Parts[0].clone();
		let Folder = IsDir || Parts.len() > 1;
		let Known = if Folder { Folders.get(&First.to_lowercase()).cloned() } else { None };
		let Name = Known.unwrap_or_else(|| {
			let There = !Used.contains(&First.to_lowercase()) && Taken(&Dest.join(&First));
			let Name = match Clash {
				Clash::Skip if There => None,
				Clash::Replace => Some(First.clone()),
				_ => Some(free_name(&First, Folder, Dest, Taken, &Used)),
			};
			if Folder {
				Folders.insert(First.to_lowercase(), Name.clone());
			}
			if let Some(n) = &Name
				&& Used.insert(n.to_lowercase())
			{
				Tops.push(Dest.join(n));
			}
			Name
		});
		let Some(Name) = Name else { continue };
		Parts[0] = Name;
		Out.push(Planned {
			index: Index,
			path: Parts.iter().fold(Dest.to_path_buf(), |P, S| P.join(S)),
			is_dir: IsDir,
			size: Item.size,
			modified: Item.modified,
			replace: Clash == Clash::Replace,
		});
	}
	(Out, Tops)

}

pub fn clashes(Items: &[Item], Dest: &Path, Taken: &dyn Fn(&Path) -> bool) -> Vec<String> {

	let mut Seen = HashSet::new();
	Items
		.iter()
		.filter_map(|I| safe_rel(&I.name)?.iter().next().map(|P| P.to_string_lossy().into_owned()))
		.filter(|First| Seen.insert(First.to_lowercase()) && Taken(&Dest.join(First)))
		.collect()

}

fn system_time(Filetime: u64) -> Option<std::time::SystemTime> {

	let Since = Filetime.checked_sub(116_444_736_000_000_000u64)?;
	Some(std::time::UNIX_EPOCH + std::time::Duration::new(Since / 10_000_000, (Since % 10_000_000) as u32 * 100))

}

pub struct Progress<'a> {
	pub bytes: (u64, u64),
	pub files: (usize, usize),
	pub current: Option<&'a str>,
}

#[derive(Debug, Default)]
pub struct Pasted {
	pub arrived: Vec<PathBuf>,
	pub failed: usize,
	pub first_error: Option<String>,
	pub cancelled: bool,
}

fn formats() -> (u16, u16) {
	unsafe { (RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16, RegisterClipboardFormatW(w!("FileContents")) as u16) }
}

fn ansi_format() -> u16 {
	unsafe { RegisterClipboardFormatW(w!("FileGroupDescriptor")) as u16 }
}

pub fn clipboard_has() -> bool {

	let (Group, Contents) = formats();
	unsafe {
		(IsClipboardFormatAvailable(u32::from(Group)).is_ok() || IsClipboardFormatAvailable(u32::from(ansi_format())).is_ok())
			&& IsClipboardFormatAvailable(u32::from(Contents)).is_ok()
			&& IsClipboardFormatAvailable(u32::from(CF_HDROP.0)).is_err()
	}

}

fn listed_result(Data: &IDataObject) -> anyhow::Result<Vec<Item>> {

	let (Group, _) = formats();
	match ask(Data, Group, -1, TYMED_HGLOBAL.0 as u32) {
		Ok(List) => {
			anyhow::ensure!(List.0.tymed == TYMED_HGLOBAL.0 as u32, "the source's list of files came in a form that is not read here");
			Ok(parse_group(&unsafe { global_bytes(List.0.u.hGlobal, None) }))
		}
		Err(Wide) => {
			let List = ask(Data, ansi_format(), -1, TYMED_HGLOBAL.0 as u32).map_err(|_| Wide).context("the source's list of files")?;
			anyhow::ensure!(List.0.tymed == TYMED_HGLOBAL.0 as u32, "the source's list of files came in a form that is not read here");
			Ok(parse_group_ansi(&unsafe { global_bytes(List.0.u.hGlobal, None) }))
		}
	}

}

struct Medium(STGMEDIUM);

impl Drop for Medium {
	fn drop(&mut self) {
		unsafe { ReleaseStgMedium(&mut self.0) }
	}
}

fn ask(Data: &IDataObject, Format: u16, Index: i32, Tymed: u32) -> windows::core::Result<Medium> {

	let f = FORMATETC { cfFormat: Format, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: Index, tymed: Tymed };
	unsafe { Data.GetData(&f) }.map(Medium)

}

unsafe fn global_bytes(H: HGLOBAL, Limit: Option<u64>) -> Vec<u8> {
	unsafe {
		let Len = GlobalSize(H);
		let Len = Limit.map_or(Len, |L| Len.min(usize::try_from(L).unwrap_or(usize::MAX)));
		let P = GlobalLock(H) as *const u8;
		if P.is_null() {
			return Vec::new();
		}
		let v = std::slice::from_raw_parts(P, Len).to_vec();
		let _ = GlobalUnlock(H);
		v
	}
}

fn pour(Data: &IDataObject, Contents: u16, P: &Planned, File: &mut std::fs::File, Wrote: &mut dyn FnMut(u64), Cancel: &AtomicBool) -> anyhow::Result<bool> {

	let medium = ask(Data, Contents, P.index as i32, (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_ISTORAGE.0) as u32).context("the source did not hand the file over")?;
	if medium.0.tymed == TYMED_ISTREAM.0 as u32 {
		let Stream: IStream = unsafe { (*medium.0.u.pstm).clone() }.context("the source handed over no stream")?;
		unsafe {
			let _ = Stream.Seek(0, STREAM_SEEK_SET, None);
		}
		let mut Buf = vec![0u8; 1 << 20];
		loop {
			if Cancel.load(Ordering::Relaxed) {
				return Ok(false);
			}
			let mut Got = 0u32;
			unsafe { Stream.Read(Buf.as_mut_ptr() as *mut c_void, Buf.len() as u32, Some(&mut Got)) }.ok().context("reading from the source")?;
			if Got == 0 {
				return Ok(true);
			}
			File.write_all(&Buf[..Got as usize])?;
			Wrote(u64::from(Got));
		}
	}
	if medium.0.tymed == TYMED_HGLOBAL.0 as u32 {
		let Bytes = unsafe { global_bytes(medium.0.u.hGlobal, P.size) };
		File.write_all(&Bytes)?;
		Wrote(Bytes.len() as u64);
		return Ok(true);
	}
	if medium.0.tymed == TYMED_ISTORAGE.0 as u32 {
		let Storage = unsafe { (*medium.0.u.pstg).clone() }.context("the source handed over no storage")?;
		let Bytes = storage_bytes(&Storage)?;
		File.write_all(&Bytes)?;
		Wrote(Bytes.len() as u64);
		return Ok(true);
	}
	anyhow::bail!("the source hands the file over in a form that is not read here (medium {})", medium.0.tymed)

}

fn storage_bytes(Source: &windows::Win32::System::Com::StructuredStorage::IStorage) -> anyhow::Result<Vec<u8>> {

	use windows::Win32::System::Com::StructuredStorage::{CreateILockBytesOnHGlobal, GetHGlobalFromILockBytes, StgCreateDocfileOnILockBytes};
	unsafe {
		let Bytes = CreateILockBytesOnHGlobal(None, true).context("a compound file in memory")?;
		let Copy = StgCreateDocfileOnILockBytes(&Bytes, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0).context("a compound file in memory")?;
		Source.CopyTo(None, None, &Copy).context("copying the source's storage")?;
		Copy.Commit(0).context("writing the compound file")?;
		drop(Copy);
		let mut Stat = STATSTG::default();
		Bytes.Stat(&mut Stat, STATFLAG_NONAME.0 as u32).context("the compound file's size")?;
		let H = GetHGlobalFromILockBytes(&Bytes).context("the compound file's memory")?;
		Ok(global_bytes(H, Some(Stat.cbSize)))
	}

}

pub fn write_all(Data: &IDataObject, Dest: &Path, Progress: &mut dyn FnMut(Progress), Cancel: &AtomicBool) -> anyhow::Result<Pasted> {
	write_all_with(Data, Dest, Clash::KeepBoth, Progress, Cancel)
}

pub fn write_all_with(Data: &IDataObject, Dest: &Path, Clash: Clash, Progress: &mut dyn FnMut(Progress), Cancel: &AtomicBool) -> anyhow::Result<Pasted> {

	let (_, Contents) = formats();
	let Items = listed_result(Data)?;
	let (Planned, Arrived) = plan_with(&Items, Dest, &|P| P.symlink_metadata().is_ok(), Clash);
	if Planned.is_empty() && Clash == Clash::Skip {
		return Ok(Pasted::default());
	}
	anyhow::ensure!(!Planned.is_empty(), "the source lists no file that can be written");
	let Total: u64 = Planned.iter().filter(|P| !P.is_dir).filter_map(|P| P.size).sum();
	let Files = Planned.iter().filter(|P| !P.is_dir).count();
	let mut Out = Pasted { arrived: Arrived, ..Default::default() };
	let (mut Done, mut Finished) = (0u64, 0usize);
	let Fail = |Out: &mut Pasted, P: &Planned, Why: String| {
		Out.failed += 1;
		Out.first_error.get_or_insert_with(|| format!("{}: {Why}", P.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
	};
	for P in &Planned {
		if Cancel.load(Ordering::Relaxed) {
			Out.cancelled = true;
			break;
		}
		if P.is_dir {
			if let Err(E) = std::fs::create_dir_all(&P.path) {
				Fail(&mut Out, P, E.to_string());
			}
			continue;
		}
		let Name = P.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		Progress(Progress { bytes: (Done, Total), files: (Finished, Files), current: Some(&Name) });
		let Replacing = P.replace && P.path.is_file();
		let Target = P.path.clone();
		let P = &Planned { path: if Replacing { part_path(&P.path) } else { P.path.clone() }, ..P.clone() };
		let Made = P.path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&P.path));
		let mut File = match Made {
			Ok(f) => f,
			Err(E) => {
				Fail(&mut Out, P, E.to_string());
				continue;
			}
		};
		let Before = Done;
		let Poured = pour(Data, Contents, P, &mut File, &mut |n| {
			Done += n;
			Progress(Progress { bytes: (Done, Total), files: (Finished, Files), current: None });
		}, Cancel);
		match Poured {
			Ok(true) => {
				if let Some(T) = P.modified.and_then(system_time) {
					let _ = File.set_modified(T);
				}
				drop(File);
				if Replacing && let Err(E) = std::fs::rename(&P.path, &Target) {
					let _ = std::fs::remove_file(&P.path);
					Fail(&mut Out, P, E.to_string());
					continue;
				}
				Finished += 1;
			}
			Ok(false) | Err(_) => {
				drop(File);
				let _ = std::fs::remove_file(&P.path);
				Done = Before;
				match Poured {
					Err(E) => Fail(&mut Out, P, format!("{E:#}")),
					_ => {
						Out.cancelled = true;
						break;
					}
				}
			}
		}
	}
	Progress(Progress { bytes: (Done, Total), files: (Finished, Files), current: None });
	Out.arrived.retain(|P| P.symlink_metadata().is_ok());
	Ok(Out)

}

fn part_path(path: &Path) -> PathBuf {

	let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	path.with_file_name(format!("{Name}.{}.rfpart", std::process::id()))

}

pub fn clipboard_clashes(Dest: &Path) -> anyhow::Result<Vec<String>> {

	struct Ole(bool);
	impl Drop for Ole {
		fn drop(&mut self) {
			if self.0 {
				unsafe { OleUninitialize() }
			}
		}
	}
	let _ole = Ole(unsafe { OleInitialize(None) }.is_ok());
	let Data = unsafe { OleGetClipboard() }.context("the clipboard's data object")?;
	let Items = listed(&Data).unwrap_or_default();
	Ok(clashes(&Items, Dest, &|P| P.symlink_metadata().is_ok()))

}

pub fn paste_clipboard(Dest: &Path, Progress: &mut dyn FnMut(Progress), Cancel: &AtomicBool) -> anyhow::Result<Pasted> {
	paste_clipboard_with(Dest, Clash::KeepBoth, Progress, Cancel)
}

const STREAM_CHUNK: usize = 256 << 10;

const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(50);

enum StreamEvent {
	Plan { planned: Vec<Planned>, arrived: Vec<PathBuf> },
	Dir(usize),
	StartFile(usize),
	Chunk(Vec<u8>),
	EndFile,
	FailFile(String),
	Fatal(String),
	Done,
}

struct ActiveFile {
	idx: usize,
	path: PathBuf,
	target: PathBuf,
	replacing: bool,
	modified: Option<u64>,
	before: u64,
	file: std::fs::File,
}

fn abort_active(Active: &mut Option<ActiveFile>, Done: &mut u64) {
	if let Some(a) = Active.take() {
		drop(a.file);
		let _ = std::fs::remove_file(&a.path);
		*Done = a.before;
	}
}

fn take_chunk_buf(FreeRx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<u8> {
	match FreeRx.try_recv() {
		Ok(mut Buf) if Buf.capacity() == STREAM_CHUNK => {
			Buf.resize(STREAM_CHUNK, 0);
			Buf
		}
		_ => vec![0u8; STREAM_CHUNK],
	}
}

fn stream_item(
	Data: &IDataObject,
	Contents: u16,
	P: &Planned,
	Tx: &std::sync::mpsc::SyncSender<StreamEvent>,
	FreeRx: &std::sync::mpsc::Receiver<Vec<u8>>,
	Stop: &AtomicBool,
) -> anyhow::Result<()> {

	let medium = ask(Data, Contents, P.index as i32, (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_ISTORAGE.0) as u32)
		.context("the source did not hand the file over")?;
	if medium.0.tymed == TYMED_ISTREAM.0 as u32 {
		let Stream: IStream = unsafe { (*medium.0.u.pstm).clone() }.context("the source handed over no stream")?;
		unsafe {
			let _ = Stream.Seek(0, STREAM_SEEK_SET, None);
		}
		loop {
			if Stop.load(Ordering::Acquire) {
				return Ok(());
			}
			let mut Buf = take_chunk_buf(FreeRx);
			let mut Got = 0u32;
			unsafe { Stream.Read(Buf.as_mut_ptr() as *mut c_void, Buf.len() as u32, Some(&mut Got)) }
				.ok()
				.context("reading from the source")?;
			if Stop.load(Ordering::Acquire) || Got == 0 {
				return Ok(());
			}
			Buf.truncate(Got as usize);
			if Tx.send(StreamEvent::Chunk(Buf)).is_err() {
				return Ok(());
			}
		}
	}
	if medium.0.tymed == TYMED_HGLOBAL.0 as u32 {
		let Bytes = unsafe { global_bytes(medium.0.u.hGlobal, P.size) };
		if !Bytes.is_empty() && !Stop.load(Ordering::Acquire) {
			let _ = Tx.send(StreamEvent::Chunk(Bytes));
		}
		return Ok(());
	}
	if medium.0.tymed == TYMED_ISTORAGE.0 as u32 {
		let Storage = unsafe { (*medium.0.u.pstg).clone() }.context("the source handed over no storage")?;
		let Bytes = storage_bytes(&Storage)?;
		if !Bytes.is_empty() && !Stop.load(Ordering::Acquire) {
			let _ = Tx.send(StreamEvent::Chunk(Bytes));
		}
		return Ok(());
	}
	anyhow::bail!("the source hands the file over in a form that is not read here (medium {})", medium.0.tymed)

}

fn produce_data_object(
	Data: &IDataObject,
	Dest: &Path,
	Clash: Clash,
	Tx: &std::sync::mpsc::SyncSender<StreamEvent>,
	FreeRx: &std::sync::mpsc::Receiver<Vec<u8>>,
	Stop: &AtomicBool,
) {

	let (_, Contents) = formats();
	let Items = match listed_result(Data) {
		Ok(Items) => Items,
		Err(E) => {
			let _ = Tx.send(StreamEvent::Fatal(format!("{E:#}")));
			return;
		}
	};
	let (Planned, Arrived) = plan_with(&Items, Dest, &|P| P.symlink_metadata().is_ok(), Clash);
	if Planned.is_empty() && Clash == Clash::Skip {
		let _ = Tx.send(StreamEvent::Plan { planned: Vec::new(), arrived: Vec::new() });
		let _ = Tx.send(StreamEvent::Done);
		return;
	}
	if Planned.is_empty() {
		let _ = Tx.send(StreamEvent::Fatal("the source lists no file that can be written".into()));
		return;
	}
	if Tx.send(StreamEvent::Plan { planned: Planned.clone(), arrived: Arrived }).is_err() {
		return;
	}
	for (Idx, P) in Planned.iter().enumerate() {
		if Stop.load(Ordering::Acquire) {
			return;
		}
		if P.is_dir {
			if Tx.send(StreamEvent::Dir(Idx)).is_err() {
				return;
			}
			continue;
		}
		if Tx.send(StreamEvent::StartFile(Idx)).is_err() {
			return;
		}
		match stream_item(Data, Contents, P, Tx, FreeRx, Stop) {
			Ok(()) => {
				if Stop.load(Ordering::Acquire) || Tx.send(StreamEvent::EndFile).is_err() {
					return;
				}
			}
			Err(E) => {
				if Stop.load(Ordering::Acquire) || Tx.send(StreamEvent::FailFile(format!("{E:#}"))).is_err() {
					return;
				}
			}
		}
	}
	let _ = Tx.send(StreamEvent::Done);

}

fn recv_cancellable(Rx: &std::sync::mpsc::Receiver<StreamEvent>, Cancel: &AtomicBool) -> Option<StreamEvent> {
	loop {
		if Cancel.load(Ordering::Relaxed) {
			return None;
		}
		match Rx.recv_timeout(CANCEL_POLL) {
			Ok(Ev) => return Some(Ev),
			Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
			Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Some(StreamEvent::Done),
		}
	}
}

fn paste_from_sta_source<F>(
	Dest: &Path,
	Clash: Clash,
	Progress: &mut dyn FnMut(Progress),
	Cancel: &AtomicBool,
	OpenData: F,
) -> anyhow::Result<Pasted>
where
	F: FnOnce() -> anyhow::Result<IDataObject> + Send + 'static,
{

	let (Tx, Rx) = std::sync::mpsc::sync_channel::<StreamEvent>(4usize);
	let (FreeTx, FreeRx) = std::sync::mpsc::sync_channel::<Vec<u8>>(4usize + 1);
	let Stop = std::sync::Arc::new(AtomicBool::new(false));
	let StopBg = Stop.clone();
	let DestOwned = Dest.to_path_buf();
	let Handle = std::thread::Builder::new()
		.name("fw-vfiles-paste".into())
		.spawn(move || {
			struct Ole(bool);
			impl Drop for Ole {
				fn drop(&mut self) {
					if self.0 {
						unsafe { OleUninitialize() }
					}
				}
			}
			let _ole = Ole(unsafe { OleInitialize(None) }.is_ok());
			match OpenData() {
				Ok(Data) => produce_data_object(&Data, &DestOwned, Clash, &Tx, &FreeRx, &StopBg),
				Err(E) => {
					let _ = Tx.send(StreamEvent::Fatal(format!("{E:#}")));
				}
			}
		})
		.context("starting the virtual-file paste reader thread")?;

	let (Planned, Arrived) = match recv_cancellable(&Rx, Cancel) {
		None => {
			Stop.store(true, Ordering::Release);
			drop(Rx);
			return Ok(Pasted { cancelled: true, ..Default::default() });
		}
		Some(StreamEvent::Plan { planned: Planned, arrived: Arrived }) => (Planned, Arrived),
		Some(StreamEvent::Fatal(Msg)) => {
			drop(Rx);
			let _ = Handle.join();
			anyhow::bail!("{Msg}");
		}
		Some(_) => {
			drop(Rx);
			let _ = Handle.join();
			anyhow::bail!("the source ended before listing files");
		}
	};
	if Planned.is_empty() && Clash == Clash::Skip {
		drop(Rx);
		let _ = Handle.join();
		return Ok(Pasted::default());
	}

	let Total: u64 = Planned.iter().filter(|P| !P.is_dir).filter_map(|P| P.size).sum();
	let Files = Planned.iter().filter(|P| !P.is_dir).count();
	let mut Out = Pasted { arrived: Arrived, ..Default::default() };
	let (mut Done, mut Finished) = (0u64, 0usize);
	let mut Active: Option<ActiveFile> = None;
	let Fail = |Out: &mut Pasted, P: &Planned, Why: String| {
		Out.failed += 1;
		Out.first_error.get_or_insert_with(|| {
			format!("{}: {Why}", P.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
		});
	};

	loop {
		match recv_cancellable(&Rx, Cancel) {
			None => {
				abort_active(&mut Active, &mut Done);
				Stop.store(true, Ordering::Release);
				Out.cancelled = true;
				break;
			}
			Some(StreamEvent::Dir(Idx)) => {
				let P = &Planned[Idx];
				if let Err(E) = std::fs::create_dir_all(&P.path) {
					Fail(&mut Out, P, E.to_string());
				}
			}
			Some(StreamEvent::StartFile(Idx)) => {
				abort_active(&mut Active, &mut Done);
				let P = &Planned[Idx];
				let Name = P.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
				Progress(Progress { bytes: (Done, Total), files: (Finished, Files), current: Some(&Name) });
				if Cancel.load(Ordering::Relaxed) {
					Stop.store(true, Ordering::Release);
					Out.cancelled = true;
					break;
				}
				let Replacing = P.replace && P.path.is_file();
				let Target = P.path.clone();
				let WritePath = if Replacing { part_path(&P.path) } else { P.path.clone() };
				let Made = WritePath
					.parent()
					.map_or(Ok(()), std::fs::create_dir_all)
					.and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&WritePath));
				match Made {
					Ok(File) => {
						Active = Some(ActiveFile { idx: Idx, path: WritePath, target: Target, replacing: Replacing, modified: P.modified, before: Done, file: File });
					}
					Err(E) => {
						Fail(&mut Out, P, E.to_string());
					}
				}
			}
			Some(StreamEvent::Chunk(Bytes)) => {
				let mut WriteFailed = false;
				if let Some(a) = Active.as_mut() {
					if let Err(E) = a.file.write_all(&Bytes) {
						let Idx = a.idx;
						abort_active(&mut Active, &mut Done);
						Fail(&mut Out, &Planned[Idx], E.to_string());
						WriteFailed = true;
					} else {
						Done += Bytes.len() as u64;
						Progress(Progress { bytes: (Done, Total), files: (Finished, Files), current: None });
					}
				}
				if Bytes.capacity() == STREAM_CHUNK {
					let _ = FreeTx.try_send(Bytes);
				}
				if !WriteFailed && Active.is_some() && Cancel.load(Ordering::Relaxed) {
					abort_active(&mut Active, &mut Done);
					Stop.store(true, Ordering::Release);
					Out.cancelled = true;
					break;
				}
			}
			Some(StreamEvent::EndFile) => {
				if let Some(a) = Active.take() {
					if let Some(T) = a.modified.and_then(system_time) {
						let _ = a.file.set_modified(T);
					}
					drop(a.file);
					if a.replacing
						&& let Err(E) = std::fs::rename(&a.path, &a.target)
					{
						let _ = std::fs::remove_file(&a.path);
						Fail(&mut Out, &Planned[a.idx], E.to_string());
						continue;
					}
					Finished += 1;
				}
			}
			Some(StreamEvent::FailFile(Why)) => {
				if let Some(a) = Active.take() {
					drop(a.file);
					let _ = std::fs::remove_file(&a.path);
					Done = a.before;
					Fail(&mut Out, &Planned[a.idx], Why);
				}
			}
			Some(StreamEvent::Fatal(Msg)) => {
				abort_active(&mut Active, &mut Done);
				drop(Rx);
				let _ = Handle.join();
				anyhow::bail!("{Msg}");
			}
			Some(StreamEvent::Done) | Some(StreamEvent::Plan { .. }) => {
				abort_active(&mut Active, &mut Done);
				break;
			}
		}
	}

	drop(Rx);
	if !Out.cancelled {
		let _ = Handle.join();
	}
	Progress(Progress { bytes: (Done, Total), files: (Finished, Files), current: None });
	Out.arrived.retain(|P| P.symlink_metadata().is_ok());
	Ok(Out)

}

pub fn paste_clipboard_with(Dest: &Path, Clash: Clash, Progress: &mut dyn FnMut(Progress), Cancel: &AtomicBool) -> anyhow::Result<Pasted> {
	paste_from_sta_source(Dest, Clash, Progress, Cancel, || {
		unsafe { OleGetClipboard() }.context("the clipboard's data object")
	})
}

static DROP_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub fn drops_root() -> PathBuf {
	std::env::temp_dir().join("foldwick-drop")
}

const DROP_KEEP: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

fn sweep_old_drops(Root: &Path, Keep: std::time::Duration) {

	let Ok(Rd) = std::fs::read_dir(Root) else { return };
	for E in Rd.flatten() {
		let Old = E.metadata().and_then(|M| M.modified()).ok().and_then(|T| T.elapsed().ok()).is_some_and(|Age| Age > Keep);
		if Old {
			let _ = std::fs::remove_dir_all(E.path());
		}
	}

}

fn new_drop_dir(Root: &Path) -> PathBuf {

	use std::sync::atomic::AtomicU32;
	static N: AtomicU32 = AtomicU32::new(0);
	let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
	Root.join(format!("{}-{Stamp}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))

}

fn listed(Data: &IDataObject) -> Option<Vec<Item>> {
	listed_result(Data).ok()
}

fn delayed_source(Data: &IDataObject) -> Option<IDataObjectAsyncCapability> {

	let Later: IDataObjectAsyncCapability = Data.cast().ok()?;
	let f = hdrop_format();
	unsafe { (Data.QueryGetData(&f).0 == 0 && Later.GetAsyncMode().is_ok_and(|a| a.as_bool())).then_some(Later) }

}

fn hdrop_format() -> FORMATETC {
	FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

fn delayed_paths(Data: &IDataObject, Later: &IDataObjectAsyncCapability, Fetch: bool, Root: &Path) -> Option<Vec<PathBuf>> {

	if !Fetch {
		return Some(vec![Root.join("attachment")]);
	}
	unsafe {
		if let Err(E) = Later.StartOperation(None) {
			log::warn!("a drop of files made at the drop: {E}");
			return None;
		}
		let Got = ask(Data, CF_HDROP.0, -1, TYMED_HGLOBAL.0 as u32).map(|M| {
			let drop = HDROP(M.0.u.hGlobal.0);
			(0..DragQueryFileW(drop, u32::MAX, None))
				.map(|I| {
					let mut Buf = vec![0u16; DragQueryFileW(drop, I, None) as usize + 1];
					let Len = DragQueryFileW(drop, I, Some(&mut Buf)) as usize;
					PathBuf::from(String::from_utf16_lossy(&Buf[..Len]))
				})
				.collect::<Vec<_>>()
		});
		let Result = Got.as_ref().map_or_else(|E| E.code(), |_| windows::core::HRESULT(0));
		let _ = Later.EndOperation(Result, None, DROPEFFECT_COPY.0);
		Got.inspect_err(|E| log::warn!("a drop of files made at the drop: {E}")).ok().filter(|Paths| !Paths.is_empty())
	}

}

pub fn drag_paths_under(Data: &IDataObject, Fetch: bool, Root: &Path) -> Option<Vec<PathBuf>> {

	if let Some(Later) = delayed_source(Data) {
		return delayed_paths(Data, &Later, Fetch, Root);
	}
	let Items = listed(Data)?;
	let mut Slot = DROP_DIR.lock().unwrap_or_else(|E| E.into_inner());
	if !Fetch {
		let dir = Slot.get_or_insert_with(|| new_drop_dir(Root)).clone();
		let (_, Tops) = plan(&Items, &dir, &|_| false);
		return (!Tops.is_empty()).then_some(Tops);
	}
	let dir = Slot.take().unwrap_or_else(|| new_drop_dir(Root));
	drop(Slot);
	sweep_old_drops(Root, DROP_KEEP);
	std::fs::create_dir_all(&dir).ok()?;
	let Pasted = write_all(Data, &dir, &mut |_| {}, &AtomicBool::new(false));
	match Pasted {
		Ok(P) => {
			if P.failed > 0 {
				log::warn!("a drop of virtual files: {} could not be read ({})", P.failed, P.first_error.unwrap_or_default());
			}
			if P.arrived.is_empty() {
				let _ = std::fs::remove_dir(&dir);
				return None;
			}
			Some(P.arrived)
		}
		Err(E) => {
			log::warn!("a drop of virtual files: {E:#}");
			let _ = std::fs::remove_dir(&dir);
			None
		}
	}

}

pub fn keep_dropped(Paths: Vec<PathBuf>) -> Vec<PathBuf> {

	if crate::dnd::our_drag_running() {
		return Paths;
	}
	keep_under(Paths, &std::env::temp_dir(), &drops_root())

}

fn keep_under(Paths: Vec<PathBuf>, temp: &Path, Root: &Path) -> Vec<PathBuf> {

	let Lower = |P: &Path| P.to_string_lossy().trim_end_matches('\\').to_lowercase();
	let (TempL, RootL) = (format!("{}\\", Lower(temp)), format!("{}\\", Lower(Root)));
	let Inside = |P: &Path| {
		let L = Lower(P);
		L.starts_with(&TempL) && !L.starts_with(&RootL) && L != RootL.trim_end_matches('\\')
	};
	if !Paths.iter().any(|P| Inside(P)) {
		return Paths;
	}
	let dir = new_drop_dir(Root);
	if std::fs::create_dir_all(&dir).is_err() {
		return Paths;
	}
	sweep_old_drops(Root, DROP_KEEP);
	let Kept: Vec<PathBuf> = Paths
		.into_iter()
		.map(|P| {
			let Some(Name) = P.file_name().filter(|_| Inside(&P)) else { return P };
			let To = dir.join(Name);
			let mut Budget = 20_000u32;
			match link_tree(&P, &To, &mut Budget) {
				Ok(()) => To,
				Err(E) => {
					log::info!("drop: {} is dropped as it is ({E})", P.display());
					let _ = std::fs::remove_dir_all(&To);
					let _ = std::fs::remove_file(&To);
					P
				}
			}
		})
		.collect();
	let _ = std::fs::remove_dir(&dir);
	Kept

}

fn link_tree(From: &Path, To: &Path, Budget: &mut u32) -> std::io::Result<()> {

	*Budget = Budget.checked_sub(1).ok_or_else(|| std::io::Error::other("too many items"))?;
	let Meta = std::fs::symlink_metadata(From)?;
	if Meta.file_type().is_symlink() {
		return Err(std::io::Error::other("a link"));
	}
	if Meta.is_dir() {
		std::fs::create_dir(To)?;
		for E in std::fs::read_dir(From)? {
			let E = E?;
			link_tree(&E.path(), &To.join(E.file_name()), Budget)?;
		}
		Ok(())
	} else {
		std::fs::hard_link(From, To)
	}

}

pub fn drag_paths(Data: *mut c_void, Fetch: bool) -> Option<Vec<PathBuf>> {

	let Data = unsafe { IDataObject::from_raw_borrowed(&Data) }?;
	drag_paths_under(Data, Fetch, &drops_root())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_dropped_temp_file_is_kept_when_its_source_removes_it() {

		let Base = std::env::temp_dir().join(format!("fw-keep-{}", std::process::id()));
		let (temp, Root, Elsewhere) = (Base.join("temp"), Base.join("temp").join("foldwick-drop"), Base.join("elsewhere"));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(temp.join("pages")).unwrap();
		std::fs::create_dir_all(&Elsewhere).unwrap();
		std::fs::write(temp.join("page 2.pdf"), b"two").unwrap();
		std::fs::write(temp.join("pages").join("page 4.pdf"), b"four").unwrap();
		std::fs::write(Elsewhere.join("mine.txt"), b"mine").unwrap();
		let Ours = Root.join("old").join("x.txt");
		std::fs::create_dir_all(Ours.parent().unwrap()).unwrap();
		std::fs::write(&Ours, b"x").unwrap();

		let Given = vec![temp.join("page 2.pdf"), temp.join("pages"), Elsewhere.join("mine.txt"), Ours.clone()];
		let Kept = keep_under(Given.clone(), &temp, &Root);
		assert!(Kept[0].starts_with(&Root) && Kept[0].file_name() == Given[0].file_name(), "{:?}", Kept[0]);
		assert!(Kept[1].starts_with(&Root) && Kept[1].is_dir());
		assert_eq!(Kept[2], Given[2]);
		assert_eq!(Kept[3], Ours, "already ours");
		std::fs::remove_file(&Given[0]).unwrap();
		std::fs::remove_dir_all(&Given[1]).unwrap();
		assert_eq!(std::fs::read(&Kept[0]).unwrap(), b"two");
		assert_eq!(std::fs::read(Kept[1].join("page 4.pdf")).unwrap(), b"four");
		let Same = vec![Elsewhere.join("mine.txt")];
		assert_eq!(keep_under(Same.clone(), &temp, &Root), Same);
		let _ = std::fs::remove_dir_all(&Base);

	}
	use std::mem::ManuallyDrop;
	use windows::Win32::Foundation::{DV_E_FORMATETC, DV_E_LINDEX, E_NOTIMPL, E_OUTOFMEMORY, OLE_E_ADVISENOTSUPPORTED, S_OK};
	use windows::Win32::System::Com::{IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM_0, STREAM_SEEK_END};
	use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
	use windows::Win32::UI::Shell::{IDataObjectAsyncCapability_Impl, SHCreateMemStream};
	use windows::core::{BOOL, HRESULT, Ref, implement};

	type Told<'a> = (&'a str, Option<u64>, bool, Option<u64>);

	fn group(Items: &[Told]) -> Vec<u8> {

		let mut Out = (Items.len() as u32).to_le_bytes().to_vec();
		for (Name, Size, dir, Time) in Items {
			let mut d = vec![0u8; 592usize];
			let mut Flags = 0u32;
			if *dir {
				Flags |= 0x4u32;
				d[36..40].copy_from_slice(&0x10u32.to_le_bytes());
			}
			if let Some(S) = Size {
				Flags |= 0x40u32;
				d[64..68].copy_from_slice(&((*S >> 32) as u32).to_le_bytes());
				d[68..72].copy_from_slice(&(*S as u32).to_le_bytes());
			}
			if let Some(T) = Time {
				Flags |= 0x20u32;
				d[56..60].copy_from_slice(&(*T as u32).to_le_bytes());
				d[60..64].copy_from_slice(&((*T >> 32) as u32).to_le_bytes());
			}
			d[0..4].copy_from_slice(&Flags.to_le_bytes());
			for (I, U) in Name.encode_utf16().take(259).enumerate() {
				d[72 + 2 * I..74 + 2 * I].copy_from_slice(&U.to_le_bytes());
			}
			Out.extend(d);
		}
		Out

	}

	#[test]
	fn the_sources_list_is_read_item_by_item() {

		let Bytes = group(&[("rapor.pdf", Some(5_000_000_000), false, Some(133_000_000_000_000_000)), ("Klasör", None, true, None), (r"Klasör\not.txt", Some(0), false, None), ("adsız", None, false, None)]);
		assert_eq!(Bytes.len(), 4 + 4 * 592usize);
		let Items = parse_group(&Bytes);
		assert_eq!(Items.len(), 4);
		assert_eq!(Items[0], Item { name: "rapor.pdf".into(), is_dir: false, size: Some(5_000_000_000), modified: Some(133_000_000_000_000_000) });
		assert_eq!(Items[1], Item { name: "Klasör".into(), is_dir: true, size: None, modified: None });
		assert_eq!(Items[2], Item { name: r"Klasör\not.txt".into(), is_dir: false, size: Some(0), modified: None });
		assert_eq!(Items[3].size, None, "a size that was not told is not zero");
		let mut Lying = Bytes.clone();
		Lying[0..4].copy_from_slice(&1000u32.to_le_bytes());
		assert_eq!(parse_group(&Lying).len(), 4);
		assert_eq!(parse_group(&Bytes[..4 + 592usize + 10]).len(), 1);
		assert!(parse_group(&[]).is_empty());
		assert!(parse_group(&[1, 0]).is_empty());
		assert!(parse_group(&u32::MAX.to_le_bytes()).is_empty());

	}

	fn group_ansi(Items: &[Told]) -> Vec<u8> {

		let mut Out = (Items.len() as u32).to_le_bytes().to_vec();
		for (Name, Size, dir, Time) in Items {
			let mut d = vec![0u8; 332usize];
			let mut Flags = 0u32;
			if *dir {
				Flags |= 0x4u32;
				d[36..40].copy_from_slice(&0x10u32.to_le_bytes());
			}
			if let Some(S) = Size {
				Flags |= 0x40u32;
				d[64..68].copy_from_slice(&((*S >> 32) as u32).to_le_bytes());
				d[68..72].copy_from_slice(&(*S as u32).to_le_bytes());
			}
			if let Some(T) = Time {
				Flags |= 0x20u32;
				d[56..60].copy_from_slice(&(*T as u32).to_le_bytes());
				d[60..64].copy_from_slice(&((*T >> 32) as u32).to_le_bytes());
			}
			d[0..4].copy_from_slice(&Flags.to_le_bytes());
			d[72..72 + Name.len().min(259)].copy_from_slice(&Name.as_bytes()[..Name.len().min(259)]);
			Out.extend(d);
		}
		Out

	}

	#[test]
	fn an_ansi_list_is_read_and_its_files_are_written() {

		let Told: [Told; 2] = [("rapor.pdf", Some(5), false, Some(133_000_000_000_000_000)), ("Klasor", None, true, None)];
		let Bytes = group_ansi(&Told);
		assert_eq!(Bytes.len(), 4 + 2 * 332usize);
		let Items = parse_group_ansi(&Bytes);
		assert_eq!(Items[0], Item { name: "rapor.pdf".into(), is_dir: false, size: Some(5), modified: Some(133_000_000_000_000_000) });
		assert!(Items[1].is_dir);
		assert!(parse_group_ansi(&[]).is_empty());

		let dir = scratch("ansi");
		let Data: IDataObject = Source { formats: formats(), ansi: true, group: Bytes, files: vec![Some(b"hello".to_vec()), None], streams: false, storages: false }.into();
		let Got = write_all(&Data, &dir, &mut |_| {}, &AtomicBool::new(false)).unwrap();
		assert_eq!((Got.failed, Got.arrived.len()), (0, 2), "{:?}", Got.first_error);
		assert_eq!(std::fs::read(dir.join("rapor.pdf")).unwrap(), b"hello");
		assert!(dir.join("Klasor").is_dir());
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn a_folder_entry_and_the_file_in_it_are_written() {
		for (n, Folder) in [true, false].into_iter().enumerate() {
			let dir = scratch(&format!("oti-{n}"));
			let Told: [Told; 2] = [("PasteFile\x7f", None, Folder, None), ("PasteFile\x7f\\\x7f", Some(3), false, None)];
			let Files = vec![None, Some(b"one".to_vec())];
			let Data: IDataObject = Source { formats: formats(), ansi: true, group: group_ansi(&Told), files: Files, streams: true, storages: false }.into();
			let Got = write_all(&Data, &dir, &mut |_| {}, &AtomicBool::new(false)).unwrap();
			assert_eq!(Got.failed, 0, "attribute {Folder}: {:?}", Got.first_error);
			assert_eq!(Got.arrived, vec![dir.join("PasteFile\x7f")], "attribute {Folder}");
			assert_eq!(std::fs::read(dir.join("PasteFile\x7f").join("\x7f")).unwrap(), b"one");
			let _ = std::fs::remove_dir_all(&dir);
		}
	}

	#[test]
	fn an_item_with_others_under_it_is_planned_as_a_folder() {

		let Item = |Name: &str| Item { name: Name.into(), is_dir: false, size: None, modified: None };
		let Dest = Path::new(r"D:\hedef");
		let (Planned, Tops) = plan(&[Item("A"), Item(r"a\B"), Item(r"a\b\c.txt"), Item("d")], Dest, &|_| false);
		assert_eq!(Planned.iter().map(|p| p.is_dir).collect::<Vec<_>>(), [true, true, false, false]);
		assert_eq!(Planned[2].path, Dest.join(r"A\b\c.txt"), "under the folder's name, not beside it");
		assert_eq!(Tops, [Dest.join("A"), Dest.join("d")]);

	}

	#[test]
	fn a_name_from_the_source_never_leaves_the_folder_and_is_a_name_a_file_can_have() {

		let Rel = |S: &str| safe_rel(S).map(|P| P.to_string_lossy().into_owned());
		assert_eq!(Rel("a.txt").as_deref(), Some("a.txt"));
		assert_eq!(Rel(r"klasör\alt\a.txt").as_deref(), Some(r"klasör\alt\a.txt"));
		assert_eq!(Rel("klasör/alt/a.txt").as_deref(), Some(r"klasör\alt\a.txt"));
		assert_eq!(Rel(r"..\evil.txt"), None);
		assert_eq!(Rel(r"a\..\..\evil.txt"), None);
		assert_eq!(Rel(" .. /x"), None);
		assert_eq!(Rel(r"C:\Windows\x.dll").as_deref(), Some(r"C_\Windows\x.dll"));
		assert_eq!(Rel(r"\\server\share\x").as_deref(), Some(r"server\share\x"));
		assert_eq!(Rel(r"\x").as_deref(), Some("x"));
		assert_eq!(Rel("a<b>c|d?e*f\"g.txt").as_deref(), Some("a_b_c_d_e_f_g.txt"));
		assert_eq!(Rel("x.txt:gizli").as_deref(), Some("x.txt_gizli"));
		assert_eq!(Rel("ad. . ").as_deref(), Some("ad"));
		assert_eq!(Rel("a\tb").as_deref(), Some("a_b"));
		assert_eq!(Rel("NUL").as_deref(), Some("_NUL"));
		assert_eq!(Rel("con.txt").as_deref(), Some("_con.txt"));
		assert_eq!(Rel(r"x\COM1").as_deref(), Some(r"x\_COM1"));
		assert_eq!(Rel("COM0").as_deref(), Some("COM0"));
		assert_eq!(Rel("console.txt").as_deref(), Some("console.txt"));
		for none in ["", ".", r"\", "...", "  ", r".\."] {
			assert_eq!(Rel(none), None, "{none:?}");
		}

	}

	#[test]
	fn nothing_that_is_there_is_written_over_and_a_folder_stays_together() {

		let Item = |Name: &str, dir: bool| Item { name: Name.into(), is_dir: dir, size: None, modified: None };
		let Dest = Path::new(r"D:\hedef");
		let OnDisk = |P: &Path| [r"D:\hedef\a.txt", r"D:\hedef\a (2).txt", r"D:\hedef\Proje", r"D:\hedef\v1.2"].iter().any(|T| P == Path::new(T));
		let Items = [
			Item("a.txt", false),
			Item("b.txt", false),
			Item("Proje", true),
			Item(r"Proje\src\main.rs", false),
			Item(r"proje\README.md", false),
			Item("a.txt", false),
			Item(r"..\dışarı.txt", false),
			Item(r"v1.2\x", false),
			Item("B.TXT", false),
		];
		let (Planned, Tops) = plan(&Items, Dest, &OnDisk);
		let At = |I: usize| Planned.iter().find(|P| P.index == I).map(|P| P.path.to_string_lossy().into_owned());
		assert_eq!(At(0).as_deref(), Some(r"D:\hedef\a (3).txt"), "two are taken on the disk");
		assert_eq!(At(1).as_deref(), Some(r"D:\hedef\b.txt"));
		assert_eq!(At(2).as_deref(), Some(r"D:\hedef\Proje (2)"), "the folder that is there is not merged into");
		assert_eq!(At(3).as_deref(), Some(r"D:\hedef\Proje (2)\src\main.rs"));
		assert_eq!(At(4).as_deref(), Some(r"D:\hedef\Proje (2)\README.md"), "the same folder, whatever the case");
		assert_eq!(At(5).as_deref(), Some(r"D:\hedef\a (4).txt"), "a second file of the same name in one list is a second file");
		assert_eq!(At(6), None, "the one that tries to climb out is not planned");
		assert_eq!(At(7).as_deref(), Some(r"D:\hedef\v1.2 (2)\x"), "a folder's dot is not an extension");
		assert_eq!(At(8).as_deref(), Some(r"D:\hedef\B (2).TXT"), "taken by this very paste");
		assert!(Planned[2].is_dir && !Planned[3].is_dir);
		let Tops: Vec<String> = Tops.iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect();
		assert_eq!(Tops, ["a (3).txt", "b.txt", "Proje (2)", "a (4).txt", "v1.2 (2)", "B (2).TXT"]);

	}

	#[test]
	fn a_filetime_is_a_time() {

		assert_eq!(system_time(116_444_736_000_000_000), Some(std::time::UNIX_EPOCH));
		assert_eq!(system_time(116_444_736_000_000_000 + 15_000_000), Some(std::time::UNIX_EPOCH + std::time::Duration::from_millis(1500)));
		assert_eq!(system_time(5), None, "before 1970: no time is set");

	}

	#[implement(IDataObject)]
	struct Source {
		formats: (u16, u16),
		ansi: bool,
		group: Vec<u8>,
		files: Vec<Option<Vec<u8>>>,
		streams: bool,
		storages: bool,
	}

	fn global_medium(Bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
		unsafe {
			let H = GlobalAlloc(GMEM_MOVEABLE, Bytes.len() + 16)?;
			let P = GlobalLock(H) as *mut u8;
			std::ptr::copy_nonoverlapping(Bytes.as_ptr(), P, Bytes.len());
			std::ptr::write_bytes(P.add(Bytes.len()), 0xEE, 16);
			let _ = GlobalUnlock(H);
			Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: H }, pUnkForRelease: ManuallyDrop::new(None) })
		}
	}

	#[allow(non_snake_case)]
	impl IDataObject_Impl for Source_Impl {
		fn GetData(&self, f: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {

			let f = unsafe { &*f };
			if f.cfFormat == if self.ansi { ansi_format() } else { self.formats.0 } {
				return global_medium(&self.group);
			}
			if f.cfFormat != self.formats.1 {
				return Err(DV_E_FORMATETC.into());
			}
			let Bytes = self.files.get(f.lindex as usize).and_then(|b| b.as_ref()).ok_or(windows::core::Error::from(DV_E_LINDEX))?;
			if self.storages && f.tymed & TYMED_ISTORAGE.0 as u32 != 0 {
				use windows::Win32::System::Com::StructuredStorage::{CreateILockBytesOnHGlobal, StgCreateDocfileOnILockBytes};
				let St = unsafe {
					let Lb = CreateILockBytesOnHGlobal(None, true)?;
					let St = StgCreateDocfileOnILockBytes(&Lb, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0)?;
					let Body = St.CreateStream(windows::core::w!("body"), STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0)?;
					Body.Write(Bytes.as_ptr() as *const c_void, Bytes.len() as u32, None).ok()?;
					St.Commit(0)?;
					St
				};
				return Ok(STGMEDIUM { tymed: TYMED_ISTORAGE.0 as u32, u: STGMEDIUM_0 { pstg: ManuallyDrop::new(Some(St)) }, pUnkForRelease: ManuallyDrop::new(None) });
			}
			if self.streams && f.tymed & TYMED_ISTREAM.0 as u32 != 0 {
				let S = unsafe { SHCreateMemStream(Some(Bytes)) }.ok_or(windows::core::Error::from(E_OUTOFMEMORY))?;
				unsafe { S.Seek(0, STREAM_SEEK_END, None)? };
				return Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: ManuallyDrop::new(Some(S)) }, pUnkForRelease: ManuallyDrop::new(None) });
			}
			global_medium(Bytes)

		}
		fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {

			let f = unsafe { &*f };
			if f.cfFormat == if self.ansi { ansi_format() } else { self.formats.0 } || f.cfFormat == self.formats.1 { S_OK } else { DV_E_FORMATETC }

		}
		fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
			E_NOTIMPL
		}
		fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn EnumFormatEtc(&self, _: u32) -> windows::core::Result<IEnumFORMATETC> {
			Err(E_NOTIMPL.into())
		}
		fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> windows::core::Result<u32> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
		fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
		fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
	}

	fn source(Told: &[Told], Files: Vec<Option<Vec<u8>>>, Streams: bool) -> IDataObject {
		Source { formats: formats(), ansi: false, group: group(Told), files: Files, streams: Streams, storages: false }.into()
	}

	#[test]
	fn a_sources_storage_becomes_a_compound_file() {

		use windows::Win32::System::Com::StructuredStorage::StgOpenStorage;
		use windows::Win32::System::Com::{STGM_READ, STGM_SHARE_DENY_WRITE};
		let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
		let dir = scratch("storage");
		let Told: [Told; 1] = [("Teklif - Aralık.msg", None, false, None)];
		let Mail = b"Subject: teklif\r\n\r\nmerhaba".repeat(500);
		let Data: IDataObject = Source { formats: formats(), ansi: false, group: group(&Told), files: vec![Some(Mail.clone())], streams: false, storages: true }.into();
		let Got = write_all(&Data, &dir, &mut |_| {}, &AtomicBool::new(false)).unwrap();
		assert_eq!((Got.failed, Got.arrived.len()), (0, 1), "{:?}", Got.first_error);
		let path = dir.join("Teklif - Aralık.msg");
		let ReadBack = unsafe {
			let St = StgOpenStorage(&windows::core::HSTRING::from(path.as_os_str()), None, STGM_READ | STGM_SHARE_DENY_WRITE, None, 0).unwrap();
			let Body = St.OpenStream(windows::core::w!("body"), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0).unwrap();
			let mut Buf = vec![0u8; Mail.len() + 64];
			let mut n = 0u32;
			Body.Read(Buf.as_mut_ptr() as *mut c_void, Buf.len() as u32, Some(&mut n)).ok().unwrap();
			Buf.truncate(n as usize);
			Buf
		};
		assert_eq!(ReadBack, Mail, "the mail's stream comes back from the written compound file");
		let _ = std::fs::remove_dir_all(&dir);

	}

	fn scratch(Name: &str) -> PathBuf {

		let dir = std::env::temp_dir().join(format!("fw-vfiles-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).unwrap();
		dir

	}

	fn big() -> Vec<u8> {
		(0..2_500_000u32).map(|I| (I % 251) as u8).collect()
	}

	fn paste_into(dir: &Path, Streams: bool) {

		std::fs::write(dir.join("not.txt"), b"eski").unwrap();
		let When = 116_444_736_000_000_000 + 1_700_000_000 * 10_000_000;
		let Told: [Told; 6] = [
			("not.txt", Some(5), false, Some(When)),
			("Proje", None, true, None),
			(r"Proje\src\büyük.bin", Some(2_500_000), false, None),
			("boş.txt", Some(0), false, None),
			(r"..\dışarı.txt", Some(3), false, None),
			("bozuk.dat", Some(9), false, None),
		];
		let Files = vec![Some(b"yeni!".to_vec()), None, Some(big()), Some(Vec::new()), Some(b"xxx".to_vec()), None];
		let Data = source(&Told, Files, Streams);
		let mut Last = (0u64, 0u64, 0usize, 0usize);
		let mut Names = Vec::new();
		let Got = write_all(
			&Data,
			dir,
			&mut |P| {
				assert!(P.bytes.0 >= Last.0, "the bytes written never go back while files arrive");
				Last = (P.bytes.0, P.bytes.1, P.files.0, P.files.1);
				Names.extend(P.current.map(str::to_string));
			},
			&AtomicBool::new(false),
		)
		.unwrap();
		assert_eq!(std::fs::read(dir.join("not.txt")).unwrap(), b"eski");
		assert_eq!(std::fs::read(dir.join("not (2).txt")).unwrap(), b"yeni!");
		let Modified = std::fs::metadata(dir.join("not (2).txt")).unwrap().modified().unwrap();
		assert_eq!(Modified, std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000));
		assert_eq!(std::fs::read(dir.join(r"Proje\src\büyük.bin")).unwrap(), big());
		assert_eq!(std::fs::read(dir.join("boş.txt")).unwrap(), b"", "an empty file is a file (and a block's spare bytes are not its contents)");
		assert_eq!(Got.failed, 1);
		assert!(Got.first_error.as_deref().is_some_and(|e| e.starts_with("bozuk.dat")), "{:?}", Got.first_error);
		assert!(!dir.join("bozuk.dat").exists());
		assert!(!dir.parent().unwrap().join("dışarı.txt").exists());
		assert!(!Got.cancelled);
		let Arrived: Vec<String> = Got.arrived.iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect();
		assert_eq!(Arrived, ["not (2).txt", "Proje", "boş.txt"]);
		assert_eq!(Last, (5 + 2_500_000, 5 + 2_500_000 + 9, 3, 4));
		assert_eq!(Names, ["not (2).txt", "büyük.bin", "boş.txt", "bozuk.dat"]);
		let _ = std::fs::remove_dir_all(dir);

	}

	#[test]
	fn a_name_that_is_there_is_skipped_or_replaced_as_chosen() {

		let Item = |Name: &str, dir: bool| Item { name: Name.into(), is_dir: dir, size: None, modified: None };
		let Dest = Path::new(r"D:\hedef");
		let OnDisk = |P: &Path| [r"D:\hedef\test.txt", r"D:\hedef\Proje"].iter().any(|T| P == Path::new(T));
		let Items = [Item("test.txt", false), Item("new.txt", false), Item("Proje", true), Item(r"Proje\a.rs", false)];
		assert_eq!(clashes(&Items, Dest, &OnDisk), ["test.txt", "Proje"]);
		let Paths = |c: Clash| plan_with(&Items, Dest, &OnDisk, c).0.iter().map(|P| P.path.to_string_lossy().into_owned()).collect::<Vec<_>>();
		assert_eq!(Paths(Clash::Skip), [r"D:\hedef\new.txt"]);
		assert_eq!(Paths(Clash::Replace), [r"D:\hedef\test.txt", r"D:\hedef\new.txt", r"D:\hedef\Proje", r"D:\hedef\Proje\a.rs"]);
		assert!(plan_with(&Items, Dest, &OnDisk, Clash::Replace).0.iter().all(|P| P.replace));
		let (_, Tops) = plan_with(&Items, Dest, &OnDisk, Clash::Replace);
		assert_eq!(Tops.len(), 3, "each top once");

	}

	#[test]
	fn a_replaced_file_gets_the_new_contents_and_no_part_file_is_left() {

		let dir = scratch("replace");
		std::fs::write(dir.join("test.txt"), b"old").unwrap();
		let Told: [Told; 1] = [("test.txt", Some(3), false, None)];
		let Data = source(&Told, vec![Some(b"new".to_vec())], true);
		let Got = write_all_with(&Data, &dir, Clash::Replace, &mut |_| {}, &AtomicBool::new(false)).unwrap();
		assert_eq!(Got.failed, 0, "{:?}", Got.first_error);
		assert_eq!(std::fs::read(dir.join("test.txt")).unwrap(), b"new");
		assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing beside it");
		std::fs::write(dir.join("test.txt"), b"old").unwrap();
		let Data = source(&Told, vec![Some(b"new".to_vec())], true);
		let Got = write_all_with(&Data, &dir, Clash::Skip, &mut |_| {}, &AtomicBool::new(false)).unwrap();
		assert!(Got.arrived.is_empty());
		assert_eq!(std::fs::read(dir.join("test.txt")).unwrap(), b"old");
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn a_sources_streams_become_files() {
		paste_into(&scratch("streams"), true);
	}

	#[test]
	fn a_sources_global_blocks_become_files() {
		paste_into(&scratch("blocks"), false);
	}

	#[test]
	fn a_cancelled_paste_leaves_no_half_file() {

		let dir = scratch("cancel");
		let Told: [Told; 2] = [("bir.bin", Some(2_500_000), false, None), ("iki.bin", Some(2_500_000), false, None)];
		let Data = source(&Told, vec![Some(big()), Some(big())], true);
		let Cancel = AtomicBool::new(false);
		let Got = write_all(&Data, &dir, &mut |P| if P.bytes.0 > 0 { Cancel.store(true, Ordering::Relaxed) }, &Cancel).unwrap();
		assert!(Got.cancelled);
		assert_eq!(Got.failed, 0);
		assert!(Got.arrived.is_empty());
		assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "neither the half file nor the one that never began");
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn a_source_without_a_usable_list_is_an_error_and_writes_nothing() {

		let dir = scratch("empty");
		let Told: [Told; 1] = [(r"..\x", Some(1), false, None)];
		assert!(write_all(&source(&Told, vec![Some(vec![1])], true), &dir, &mut |_| {}, &AtomicBool::new(false)).is_err());
		assert!(write_all(&source(&[], Vec::new(), true), &dir, &mut |_| {}, &AtomicBool::new(false)).is_err());
		assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn a_drag_of_virtual_files_names_them_while_over_and_writes_them_at_the_drop() {

		let Root = scratch("drag");
		let Old = Root.join("old");
		std::fs::create_dir_all(&Old).unwrap();
		std::fs::write(Old.join("x"), b"x").unwrap();
		{
			use std::os::windows::fs::OpenOptionsExt;
			let f = std::fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(&Old).unwrap();
			f.set_modified(std::time::SystemTime::now() - DROP_KEEP * 2).unwrap();
		}
		let Recent = Root.join("recent");
		std::fs::create_dir_all(&Recent).unwrap();
		let Told: [Told; 3] = [("Teklif.pdf", Some(4), false, None), ("Teklif.pdf", Some(3), false, None), ("resim.png", Some(2), false, None)];
		let Data = source(&Told, vec![Some(b"%PDF".to_vec()), Some(b"two".to_vec()), Some(b"PN".to_vec())], true);
		let Over = drag_paths_under(&Data, false, &Root).unwrap();
		let Names: Vec<_> = Over.iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect();
		assert_eq!(Names, ["Teklif.pdf", "Teklif (2).pdf", "resim.png"]);
		assert!(Over.iter().all(|P| !P.exists()), "nothing is written while the drag is only over the window");
		assert_eq!(drag_paths_under(&Data, false, &Root).unwrap(), Over);
		let Dropped = drag_paths_under(&Data, true, &Root).unwrap();
		assert_eq!(Dropped, Over, "the drop's files are where the drag said they would be");
		assert_eq!(std::fs::read(&Dropped[0]).unwrap(), b"%PDF");
		assert_eq!(std::fs::read(&Dropped[1]).unwrap(), b"two");
		assert!(!Old.exists() && Recent.exists());
		let Next = drag_paths_under(&Data, false, &Root).unwrap();
		assert_ne!(Next[0].parent(), Dropped[0].parent());
		assert!(drag_paths_under(&source(&[], Vec::new(), true), true, &Root).is_none());
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[implement(IDataObject, IDataObjectAsyncCapability)]
	struct DelayedSource {
		path: String,
		started: std::sync::Arc<AtomicBool>,
	}

	#[allow(non_snake_case)]
	impl IDataObject_Impl for DelayedSource_Impl {
		fn GetData(&self, f: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {

			if unsafe { (*f).cfFormat } != CF_HDROP.0 || !self.started.load(Ordering::Relaxed) {
				return Err(DV_E_FORMATETC.into());
			}
			let mut Bytes = 20u32.to_le_bytes().to_vec();
			Bytes.extend([0u8; 12]);
			Bytes.extend(1u32.to_le_bytes());
			Bytes.extend(self.path.encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes));
			global_medium(&Bytes)

		}
		fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
			if unsafe { (*f).cfFormat } == CF_HDROP.0 { S_OK } else { DV_E_FORMATETC }
		}
		fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
			E_NOTIMPL
		}
		fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn EnumFormatEtc(&self, _: u32) -> windows::core::Result<IEnumFORMATETC> {
			Err(E_NOTIMPL.into())
		}
		fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> windows::core::Result<u32> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
		fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
		fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
	}

	#[allow(non_snake_case)]
	impl IDataObjectAsyncCapability_Impl for DelayedSource_Impl {
		fn SetAsyncMode(&self, _: BOOL) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn GetAsyncMode(&self) -> windows::core::Result<BOOL> {
			Ok(true.into())
		}
		fn StartOperation(&self, _: Ref<windows::Win32::System::Com::IBindCtx>) -> windows::core::Result<()> {

			self.started.store(true, Ordering::Relaxed);
			Ok(())

		}
		fn InOperation(&self) -> windows::core::Result<BOOL> {
			Ok(self.started.load(Ordering::Relaxed).into())
		}
		fn EndOperation(&self, _: HRESULT, _: Ref<windows::Win32::System::Com::IBindCtx>, _: u32) -> windows::core::Result<()> {

			self.started.store(false, Ordering::Relaxed);
			Ok(())

		}
	}

	#[test]
	fn a_drag_whose_files_are_made_at_the_drop_is_taken_and_asked_for() {

		let Started = std::sync::Arc::new(AtomicBool::new(false));
		let Data: IDataObject = DelayedSource { path: r"C:\Temp\chrome_drag1\Teklif.pdf".into(), started: Started.clone() }.into();
		let Root = PathBuf::from(r"C:\Temp\foldwick-drop");
		assert_eq!(drag_paths_under(&Data, false, &Root), Some(vec![Root.join("attachment")]));
		assert!(!Started.load(Ordering::Relaxed), "nothing is asked for while the drag is only over the window");
		assert_eq!(drag_paths_under(&Data, true, &Root), Some(vec![PathBuf::from(r"C:\Temp\chrome_drag1\Teklif.pdf")]));
		assert!(!Started.load(Ordering::Relaxed), "the operation is ended");

	}

	#[implement(IStream)]
	struct StallingStream {
		first_chunk: Vec<u8>,
		served_first: AtomicBool,
		stalled: std::sync::Arc<AtomicBool>,
		gate: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
	}

	#[allow(non_snake_case)]
	impl windows::Win32::System::Com::ISequentialStream_Impl for StallingStream_Impl {
		fn Read(&self, Pv: *mut c_void, Cb: u32, Pcbread: *mut u32) -> HRESULT {

			if !self.served_first.swap(true, Ordering::AcqRel) {
				let n = self.first_chunk.len().min(Cb as usize);
				unsafe {
					std::ptr::copy_nonoverlapping(self.first_chunk.as_ptr(), Pv as *mut u8, n);
					if !Pcbread.is_null() {
						*Pcbread = n as u32;
					}
				}
				return S_OK;
			}
			self.stalled.store(true, Ordering::Release);
			let (Lock, Cv) = &*self.gate;
			let mut Released = Lock.lock().unwrap();
			while !*Released {
				Released = Cv.wait(Released).unwrap();
			}
			if !Pcbread.is_null() {
				unsafe { *Pcbread = 0 };
			}
			S_OK

		}
		fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
			E_NOTIMPL
		}
	}

	#[allow(non_snake_case)]
	impl windows::Win32::System::Com::IStream_Impl for StallingStream_Impl {
		fn Seek(&self, _: i64, _: windows::Win32::System::Com::STREAM_SEEK, Plibnewposition: *mut u64) -> windows::core::Result<()> {

			if !Plibnewposition.is_null() {
				unsafe { *Plibnewposition = 0 };
			}
			Ok(())

		}
		fn SetSize(&self, _: u64) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn Commit(&self, _: &windows::Win32::System::Com::STGC) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn Revert(&self) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn LockRegion(&self, _: u64, _: u64, _: &windows::Win32::System::Com::LOCKTYPE) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn Stat(&self, _: *mut STATSTG, _: &windows::Win32::System::Com::STATFLAG) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn Clone(&self) -> windows::core::Result<IStream> {
			Err(E_NOTIMPL.into())
		}
	}

	#[implement(IDataObject)]
	struct StallingSource {
		formats: (u16, u16),
		group: Vec<u8>,
		ready_files: Vec<Option<Vec<u8>>>,
		stall_index: usize,
		stall_chunk: Vec<u8>,
		stalled: std::sync::Arc<AtomicBool>,
		gate: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
	}

	#[allow(non_snake_case)]
	impl IDataObject_Impl for StallingSource_Impl {
		fn GetData(&self, f: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {

			let f = unsafe { &*f };
			if f.cfFormat == self.formats.0 {
				return global_medium(&self.group);
			}
			if f.cfFormat != self.formats.1 {
				return Err(DV_E_FORMATETC.into());
			}
			let Idx = f.lindex as usize;
			if Idx == self.stall_index {
				let S: IStream = StallingStream {
					first_chunk: self.stall_chunk.clone(),
					served_first: AtomicBool::new(false),
					stalled: self.stalled.clone(),
					gate: self.gate.clone(),
				}
				.into();
				return Ok(STGMEDIUM {
					tymed: TYMED_ISTREAM.0 as u32,
					u: STGMEDIUM_0 { pstm: ManuallyDrop::new(Some(S)) },
					pUnkForRelease: ManuallyDrop::new(None),
				});
			}
			let Bytes = self.ready_files.get(Idx).and_then(|b| b.as_ref()).ok_or(windows::core::Error::from(DV_E_LINDEX))?;
			let S = unsafe { SHCreateMemStream(Some(Bytes)) }.ok_or(windows::core::Error::from(E_OUTOFMEMORY))?;
			Ok(STGMEDIUM {
				tymed: TYMED_ISTREAM.0 as u32,
				u: STGMEDIUM_0 { pstm: ManuallyDrop::new(Some(S)) },
				pUnkForRelease: ManuallyDrop::new(None),
			})

		}
		fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {

			let f = unsafe { &*f };
			if f.cfFormat == self.formats.0 || f.cfFormat == self.formats.1 { S_OK } else { DV_E_FORMATETC }

		}
		fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
			E_NOTIMPL
		}
		fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn EnumFormatEtc(&self, _: u32) -> windows::core::Result<IEnumFORMATETC> {
			Err(E_NOTIMPL.into())
		}
		fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> windows::core::Result<u32> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
		fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
		fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
			Err(OLE_E_ADVISENOTSUPPORTED.into())
		}
	}

	#[test]
	fn a_stalled_stream_read_still_cancels_and_releases_the_partial_file() {

		let dir = scratch("stalled-cancel");
		let Stalled = std::sync::Arc::new(AtomicBool::new(false));
		let Gate = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
		let Cancel = std::sync::Arc::new(AtomicBool::new(false));
		let FirstDone = std::sync::Arc::new(AtomicBool::new(false));
		let FirstWait = FirstDone.clone();
		let StalledWait = Stalled.clone();
		let CancelTrigger = Cancel.clone();
		let Canceller = std::thread::spawn(move || {
			let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
			while !(StalledWait.load(Ordering::Acquire) && FirstWait.load(Ordering::Acquire)) && std::time::Instant::now() < Deadline {
				std::thread::sleep(std::time::Duration::from_millis(10));
			}
			assert!(StalledWait.load(Ordering::Acquire), "mock stream never entered its stalled Read");
			CancelTrigger.store(true, Ordering::Relaxed);
		});

		let StalledSrc = Stalled.clone();
		let GateSrc = Gate.clone();
		let Started = std::time::Instant::now();
		let Got = paste_from_sta_source(&dir, Clash::KeepBoth, &mut |P| FirstDone.store(P.files.0 >= 1, Ordering::Release), &Cancel, move || {
			let Told: [Told; 2] = [("done.txt", Some(8), false, None), ("stalled.pptx", Some(200_000), false, None)];
			let Src: IDataObject = StallingSource {
				formats: formats(),
				group: group(&Told),
				ready_files: vec![Some(b"finished".to_vec()), None],
				stall_index: 1,
				stall_chunk: vec![0x5Au8; 16 * 1024],
				stalled: StalledSrc,
				gate: GateSrc,
			}
			.into();
			Ok(Src)
		})
		.unwrap();
		let Elapsed = Started.elapsed();
		Canceller.join().unwrap();

		assert!(Got.cancelled, "stalled paste should report cancelled");
		assert_eq!(Got.failed, 0, "{:?}", Got.first_error);
		assert!(Elapsed < std::time::Duration::from_secs(3), "cancel took too long: {Elapsed:?}");
		assert_eq!(Got.arrived, vec![dir.join("done.txt")]);
		assert_eq!(std::fs::read(dir.join("done.txt")).unwrap(), b"finished");
		assert!(!dir.join("stalled.pptx").exists(), "partial destination file must be removed on cancel");
		std::fs::write(dir.join("stalled.pptx"), b"unlocked").unwrap();
		assert_eq!(std::fs::read(dir.join("stalled.pptx")).unwrap(), b"unlocked");

		{
			let (Lock, Cv) = &*Gate;
			*Lock.lock().unwrap() = true;
			Cv.notify_all();
		}
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn a_stalled_replace_cancel_keeps_the_original_file_and_removes_the_part_file() {

		let dir = scratch("stalled-replace");
		let Target = dir.join("deck.pptx");
		std::fs::write(&Target, b"original-deck").unwrap();

		let Stalled = std::sync::Arc::new(AtomicBool::new(false));
		let Gate = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
		let Cancel = std::sync::Arc::new(AtomicBool::new(false));
		let StalledWait = Stalled.clone();
		let CancelTrigger = Cancel.clone();
		let Canceller = std::thread::spawn(move || {
			let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
			while !StalledWait.load(Ordering::Acquire) && std::time::Instant::now() < Deadline {
				std::thread::sleep(std::time::Duration::from_millis(10));
			}
			assert!(StalledWait.load(Ordering::Acquire));
			CancelTrigger.store(true, Ordering::Relaxed);
		});

		let StalledSrc = Stalled.clone();
		let GateSrc = Gate.clone();
		let Got = paste_from_sta_source(&dir, Clash::Replace, &mut |_| {}, &Cancel, move || {
			let Told: [Told; 1] = [("deck.pptx", Some(100_000), false, None)];
			let Src: IDataObject = StallingSource {
				formats: formats(),
				group: group(&Told),
				ready_files: vec![None],
				stall_index: 0,
				stall_chunk: vec![0xAAu8; 8 * 1024],
				stalled: StalledSrc,
				gate: GateSrc,
			}
			.into();
			Ok(Src)
		})
		.unwrap();
		Canceller.join().unwrap();

		assert!(Got.cancelled);
		assert_eq!(Got.failed, 0);
		assert_eq!(std::fs::read(&Target).unwrap(), b"original-deck");
		assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no .rfpart file may remain");

		{
			let (Lock, Cv) = &*Gate;
			*Lock.lock().unwrap() = true;
			Cv.notify_all();
		}
		let _ = std::fs::remove_dir_all(&dir);

	}
}
