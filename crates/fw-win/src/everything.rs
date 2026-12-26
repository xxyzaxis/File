use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, HWND_MESSAGE, MSG,
	MSGFLT_ALLOW, RegisterClassW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, TranslateMessage, WINDOW_EX_STYLE, WM_COPYDATA,
	WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::wide::wide;

const TIMEOUT: Duration = Duration::from_millis(1500);

const REUSE_FOR: Duration = Duration::from_secs(10);

static RECENT: Mutex<Vec<(String, Instant, Arc<HashMap<String, u64>>)>> = Mutex::new(Vec::new());

fn parent_key(Parent: &Path) -> String {
	Parent.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

pub fn forget(Parent: &Path) {

	let Key = parent_key(Parent);
	RECENT.lock().retain(|(P, ..)| *P != Key);

}

fn sizes_in(Parent: &Path) -> Option<(Arc<HashMap<String, u64>>, bool)> {

	let Key = parent_key(Parent);
	{
		let mut Recent = RECENT.lock();
		Recent.retain(|(_, At, _)| At.elapsed() < REUSE_FOR);
		if let Some((.., Sizes)) = Recent.iter().find(|(P, ..)| *P == Key) {
			return Some((Sizes.clone(), true));
		}
	}
	let Search = format!("parent:\"{}\" folder:", Parent.to_string_lossy().trim_end_matches('\\'));
	let Found = query(&Search, 0x01u32 | 0x10u32, false).map_err(|E| log::info!("Everything: {E:#}")).ok()?;
	let Sizes: Arc<HashMap<String, u64>> = Arc::new(Found.into_iter().filter_map(|F| F.size.map(|S| (F.name.to_lowercase(), S))).collect());
	let mut Recent = RECENT.lock();
	Recent.retain(|(P, ..)| *P != Key);
	if Recent.len() >= 8usize {
		Recent.remove(0);
	}
	Recent.push((Key, Instant::now(), Sizes.clone()));
	Some((Sizes, false))

}

fn everything_window() -> Option<HWND> {
	unsafe {
		FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"), PCWSTR::null())
			.ok()
			.filter(|H| !H.is_invalid())
			.or_else(|| FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), PCWSTR::null()).ok().filter(|H| !H.is_invalid()))
	}
}

pub fn available() -> bool {
	everything_window().is_some()
}

static AWAITED: Mutex<Option<(usize, Sender<Vec<u8>>)>> = Mutex::new(None);
static QUERY: Mutex<u32> = Mutex::new(0);

extern "system" fn receiver_proc(Hwnd: HWND, Msg: u32, Wparam: WPARAM, Lparam: LPARAM) -> LRESULT {

	if Msg == WM_COPYDATA {
		if Lparam.0 == 0 {
			return LRESULT(0);
		}
		let Cds = unsafe { &*(Lparam.0 as *const COPYDATASTRUCT) };
		let mut Awaited = AWAITED.lock();
		if let Some((Id, Tx)) = Awaited.as_ref()
			&& *Id == Cds.dwData
		{
			const MAX_COPYDATA: usize = 64 * 1024 * 1024;
			let Len = Cds.cbData as usize;
			let Bytes = if Cds.lpData.is_null() || Len == 0 || Len > MAX_COPYDATA {
				Vec::new()
			} else {
				unsafe { std::slice::from_raw_parts(Cds.lpData as *const u8, Len) }.to_vec()
			};
			let _ = Tx.send(Bytes);
			*Awaited = None;
		}
		return LRESULT(1);
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wparam, Lparam) }

}

fn receiver() -> Option<isize> {

	static HWND_: OnceLock<Option<isize>> = OnceLock::new();
	*HWND_.get_or_init(|| {
		let (Tx, Rx) = channel();
		std::thread::Builder::new()
			.name("fw-everything".into())
			.spawn(move || unsafe {
				let Class = w!("foldwick_everything_reply");
				let Wc = WNDCLASSW {
					lpfnWndProc: Some(receiver_proc),
					hInstance: GetModuleHandleW(None).map(Into::into).unwrap_or_default(),
					lpszClassName: Class,
					..Default::default()
				};
				RegisterClassW(&Wc);
				let Hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), Class, PCWSTR::null(), WS_OVERLAPPED, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None);
				let Ok(Hwnd) = Hwnd else {
					let _ = Tx.send(None);
					return;
				};
				let _ = ChangeWindowMessageFilterEx(Hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
				let _ = Tx.send(Some(Hwnd.0 as isize));
				let mut Msg = MSG::default();
				while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			})
			.ok()?;
		Rx.recv().ok().flatten()
	})

}

struct Found {
	name: String,
	dir: bool,
	size: Option<u64>,
}

fn query(Search: &str, Request: u32, MatchCase: bool) -> anyhow::Result<Vec<Found>> {
	query_with(Search, Request, 0x10u32 | if MatchCase { 0x01u32 } else { 0 }, u32::MAX, 1u32)
}

fn query_with(Search: &str, Request: u32, SearchFlags: u32, MaxResults: u32, SortType: u32) -> anyhow::Result<Vec<Found>> {

	let everything = everything_window().ok_or_else(|| anyhow::anyhow!("Everything is not running"))?;
	let ReplyTo = receiver().ok_or_else(|| anyhow::anyhow!("no window for Everything's reply"))?;
	let mut Serial = QUERY.lock();
	*Serial = Serial.wrapping_add(1).max(1);
	let Id = *Serial as usize + 0x5246_0000;

	let Text = wide(Search);
	let Header: [u32; 7] = [
		ReplyTo as u32,
		Id as u32,
		SearchFlags,
		0,
		MaxResults,
		Request,
		SortType,
	];
	let mut Buf: Vec<u8> = Vec::with_capacity(28 + Text.len() * 2);
	for V in Header {
		Buf.extend_from_slice(&V.to_le_bytes());
	}
	for C in &Text {
		Buf.extend_from_slice(&C.to_le_bytes());
	}
	let Cds = COPYDATASTRUCT { dwData: 18usize, cbData: Buf.len() as u32, lpData: Buf.as_mut_ptr().cast() };

	let (Tx, Rx) = channel();
	*AWAITED.lock() = Some((Id, Tx));
	let Sent = unsafe {
		SendMessageTimeoutW(
			everything,
			WM_COPYDATA,
			WPARAM(ReplyTo as usize),
			LPARAM(&Cds as *const _ as isize),
			SMTO_BLOCK | SMTO_ABORTIFHUNG,
			TIMEOUT.as_millis() as u32,
			None,
		)
	};
	if Sent.0 == 0 {
		*AWAITED.lock() = None;
		anyhow::bail!("Everything did not take the query");
	}
	let Reply = Rx.recv_timeout(TIMEOUT);
	*AWAITED.lock() = None;
	parse(&Reply.map_err(|_| anyhow::anyhow!("Everything did not answer"))?)

}

fn parse(B: &[u8]) -> anyhow::Result<Vec<Found>> {

	if B.len() < 20 {
		anyhow::bail!("short reply");
	}
	let U32At = |O: usize| -> anyhow::Result<u32> {
		let End = O.checked_add(4).ok_or_else(|| anyhow::anyhow!("short reply"))?;
		B.get(O..End).map(|S| u32::from_le_bytes(S.try_into().unwrap())).ok_or_else(|| anyhow::anyhow!("short reply"))
	};
	let Numitems = U32At(4)? as usize;
	let MaxItems = (B.len() - 20) / 8;
	if Numitems > MaxItems {
		anyhow::bail!("short reply");
	}
	let Request = U32At(12)?;
	let mut Out = Vec::with_capacity(Numitems);
	for I in 0..Numitems {
		let ItemFlags = U32At(20 + I * 8)?;
		let Dir = ItemFlags & (0x01u32 | 0x02u32) != 0;
		let mut P = U32At(20 + I * 8 + 4)? as usize;
		let mut Name = String::new();
		let Text = |P: &mut usize| -> anyhow::Result<String> {
			let Len = U32At(*P)? as usize;
			let Start = P.checked_add(4).ok_or_else(|| anyhow::anyhow!("short reply"))?;
			let ByteLen = Len.checked_mul(2).ok_or_else(|| anyhow::anyhow!("short reply"))?;
			let End = Start.checked_add(ByteLen).ok_or_else(|| anyhow::anyhow!("short reply"))?;
			let Next = End.checked_add(2).ok_or_else(|| anyhow::anyhow!("short reply"))?;
			let S = B.get(Start..End).ok_or_else(|| anyhow::anyhow!("short reply"))?;
			let Units: Vec<u16> = S.chunks_exact(2).map(|C| u16::from_le_bytes([C[0], C[1]])).collect();
			*P = Next;
			Ok(String::from_utf16_lossy(&Units))
		};
		if Request & 0x01u32 != 0 {
			Name = Text(&mut P)?;
		}
		if Request & 0x02u32 != 0 {
			Text(&mut P)?;
		}
		if Request & 0x04u32 != 0 {
			Name = Text(&mut P)?;
		}
		if Request & 0x08u32 != 0 {
			Text(&mut P)?;
		}
		let Size = if Request & 0x10u32 != 0 {
			let S = B.get(P..P + 8).ok_or_else(|| anyhow::anyhow!("short reply"))?;
			let V = i64::from_le_bytes(S.try_into().unwrap());
			(V >= 0).then_some(V as u64)
		} else {
			None
		};
		Out.push(Found { name: Name, dir: Dir, size: Size });
	}
	Ok(Out)

}

pub fn folder_sizes(Dirs: &[PathBuf]) -> HashMap<PathBuf, u64> {

	let T0 = std::time::Instant::now();
	let mut Out = HashMap::new();
	if !available() {
		return Out;
	}
	let mut ByParent: HashMap<&Path, Vec<&PathBuf>> = HashMap::new();
	for D in Dirs {
		if let Some(Parent) = D.parent() {
			ByParent.entry(Parent).or_default().push(D);
		}
	}
	let (mut Queries, mut Reused) = (0, 0);
	for (Parent, Wanted) in ByParent {
		let Sizes = match sizes_in(Parent) {
			Some((Sizes, true)) => {
				Reused += 1;
				Sizes
			}
			Some((Sizes, false)) => {
				Queries += 1;
				Sizes
			}
			None => {
				Queries += 1;
				Arc::default()
			}
		};
		for D in Wanted {
			let Name = D.file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
			if let Some(&S) = Sizes.get(&Name) {
				Out.insert(D.clone(), S);
				continue;
			}
			Queries += 1;
			if let Ok(Found) = query(&format!("folder:wfn:\"{}\"", D.to_string_lossy()), 0x10u32, true)
				&& let Some(S) = Found.first().and_then(|F| F.size)
			{
				Out.insert(D.clone(), S);
			}
		}
	}
	log::debug!(
		"Everything: {} of {} folder sizes in {} ms ({Queries} queries, {Reused} answers reused)",
		Out.len(),
		Dirs.len(),
		T0.elapsed().as_millis()
	);
	Out

}

fn build_search_expr(Pattern: &str, DirsOnly: bool) -> (String, u32) {

	let Trimmed = Pattern.trim();
	let HasPathSep = Trimmed.contains(['\\', '/']);
	let HasOperator = Trimmed.contains([':', '"', '|', '!']);
	let mut Parts: Vec<String> = Vec::new();
	if DirsOnly {
		Parts.push("folder:".to_string());
	}
	if HasPathSep || HasOperator {
		Parts.push(Trimmed.to_string());
		return (Parts.join(" "), 0x10u32 | if HasPathSep { 0x04u32 } else { 0 });
	}
	let Words: Vec<&str> = Trimmed.split_whitespace().collect();
	if Words.len() >= 2 {
		let (Parents, Leaf) = Words.split_at(Words.len() - 1);
		for W in Parents {
			Parts.push(format!("path:{W}"));
		}
		Parts.push(Leaf[0].to_string());
		(Parts.join(" "), 0x10u32)
	} else {
		Parts.push(Trimmed.to_string());
		(Parts.join(" "), 0x10u32)
	}

}

pub fn search(Pattern: &str, DirsOnly: bool, Max: usize) -> Vec<(PathBuf, bool)> {

	let Trimmed = Pattern.trim();
	if Trimmed.is_empty() || Max == 0 || !available() {
		return Vec::new();
	}
	let Cap = Max.min(500) as u32;
	let (Expr, Flags) = build_search_expr(Trimmed, DirsOnly);
	let mut Out = match query_with(&Expr, 0x04u32, Flags, Cap, 3u32) {
		Ok(Found) => Found.into_iter().filter(|F| !F.name.is_empty()).map(|F| (PathBuf::from(F.name), F.dir)).collect::<Vec<_>>(),
		Err(E) => {
			log::debug!("Everything search: {E:#}");
			Vec::new()
		}
	};
	if Out.is_empty() && Trimmed.contains(char::is_whitespace) && !Trimmed.contains([':', '"', '|', '!']) {
		let Fallback = if DirsOnly { format!("folder: {Trimmed}") } else { Trimmed.to_string() };
		if let Ok(Found) = query_with(&Fallback, 0x04u32, 0x10u32 | 0x04u32, Cap, 3u32) {
			Out = Found.into_iter().filter(|F| !F.name.is_empty()).map(|F| (PathBuf::from(F.name), F.dir)).collect();
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parse_rejects_oversized_numitems_without_oom() {

		let mut Buf = vec![0u8; 20];
		Buf[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
		assert!(parse(&Buf).is_err());

	}

	#[test]
	fn parse_rejects_overflowing_text_len() {

		let mut Buf = vec![0u8; 32];
		Buf[4..8].copy_from_slice(&1u32.to_le_bytes());
		Buf[12..16].copy_from_slice(&0x01u32.to_le_bytes());
		Buf[24..28].copy_from_slice(&28u32.to_le_bytes());
		Buf[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
		assert!(parse(&Buf).is_err());

	}

	#[test]
	fn parse_valid_reply() {

		let mut Buf = vec![0u8; 28];
		Buf[4..8].copy_from_slice(&1u32.to_le_bytes());
		Buf[12..16].copy_from_slice(&(0x01u32 | 0x10u32).to_le_bytes());
		Buf[20..24].copy_from_slice(&0x01u32.to_le_bytes());
		let DataOff = Buf.len() as u32;
		Buf[24..28].copy_from_slice(&DataOff.to_le_bytes());
		Buf.extend_from_slice(&2u32.to_le_bytes());
		Buf.extend_from_slice(&(b'h' as u16).to_le_bytes());
		Buf.extend_from_slice(&(b'i' as u16).to_le_bytes());
		Buf.extend_from_slice(&0u16.to_le_bytes());
		Buf.extend_from_slice(&42i64.to_le_bytes());

		let Found = parse(&Buf).unwrap();
		assert_eq!(Found.len(), 1);
		assert_eq!(Found[0].name, "hi");
		assert!(Found[0].dir);
		assert_eq!(Found[0].size, Some(42));

	}

	#[test]
	fn build_search_expr_scopes_parent_words_to_path_and_last_word_to_name() {

		assert_eq!(build_search_expr("ai foldwick", false), ("path:ai foldwick".into(), 0x10u32));
		assert_eq!(build_search_expr("ai foldwick", true), ("folder: path:ai foldwick".into(), 0x10u32));
		assert_eq!(build_search_expr("foldwick", false), ("foldwick".into(), 0x10u32));
		assert_eq!(build_search_expr(r"ai\foldwick", false), (r"ai\foldwick".into(), 0x10u32 | 0x04u32));

	}
}
