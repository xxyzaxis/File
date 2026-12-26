use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use fw_win::shellfolder::ShellChild;

use crate::t;

pub fn read_only_notice(Cx: &mut gpui::App) {
	crate::status_center::start(Cx, t!("Bu klasör salt okunur").to_string(), |_| {
		Err(anyhow::anyhow!(t!("Telefon gibi cihazlardaki öğeler burada değiştirilemez; kopyalayıp başka bir klasöre yapıştırabilirsiniz.")))
	});
}

pub fn copy_items(Cx: &mut gpui::App, Items: Vec<ShellChild>, Cut: bool) {

	if Items.is_empty() {
		return;
	}
	let (Tx, Rx) = std::sync::mpsc::channel();
	fw_win::sta::run(move |Owner| {
		if let Err(E) = fw_win::clipboard::clear(Owner) {
			log::warn!("clipboard: {E:#}");
		}
		let _ = Tx.send(fw_win::clipboard::sequence());
	});
	let Names = Items.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
	let Title = format!("{} {}", t!("Cihazdan kopyalanıyor:"), Names);
	let pending = crate::archive_view::Pending::begin();
	crate::status_center::start(Cx, Title, move |_| {
		let _pending = pending;
		let Seq = Rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(0);
		let Real = copy_to_temp(&Items)?;
		if Real.is_empty() {
			return Ok(false);
		}
		if fw_win::clipboard::sequence() != Seq {
			return Ok(true);
		}
		let Kind = if Cut { fw_win::fileops::Transfer::Move } else { fw_win::fileops::Transfer::Copy };
		let (Tx, Rx) = std::sync::mpsc::channel();
		let OnClip = Real.clone();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::set_files(Owner, &OnClip, Kind).map(|()| {
				if Kind == fw_win::fileops::Transfer::Copy {
					crate::archive_view::mark_on_clipboard(&OnClip);
				}
				fw_win::clipboard::sequence()
			}));
		});
		let Ours = Rx.recv().map_err(|_| anyhow::anyhow!("clipboard"))??;
		if Cut {
			let Originals: Vec<PathBuf> = Items.iter().filter(|c| c.fs_path.is_none()).map(|c| PathBuf::from(&c.parsing)).collect();
			let Copies: Vec<PathBuf> = Real.into_iter().filter(|P| !Items.iter().any(|c| c.fs_path.as_ref() == Some(P))).collect();
			if !Originals.is_empty() {
				std::thread::spawn(move || {
					delete_once_moved(Copies, Ours, move || {
						fw_win::shell::ensure_com();
						fw_win::fileops::delete(&Originals, true).map(|_| ())
					})
				});
			}
		}
		Ok(true)
	});

}

impl crate::folder_view::FolderView {
	pub fn show_shell_folder_menu(&mut self, Background: bool, Cx: &mut gpui::Context<Self>) {

		let fw_core::history::Location::Shell { parsing: Parsing, .. } = self.location().clone() else { return };
		let mut Sel: Vec<u32> = self.selected.iter().copied().collect();
		Sel.sort_unstable();
		let Items: Vec<PathBuf> = if Background { Vec::new() } else { Sel.iter().filter_map(|&I| self.shell_items.get(I as usize)).map(|c| PathBuf::from(&c.parsing)).collect() };
		let (Tx, Rx) = futures::channel::oneshot::channel();
		fw_win::sta::run(move |Owner| {
			let mut Pt = windows::Win32::Foundation::POINT::default();
			unsafe {
				let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut Pt);
			}
			let R = match Items.as_slice() {
				[] => fw_win::ctxmenu::show_for_background(Owner, std::path::Path::new(&Parsing), (Pt.x, Pt.y), false, &[]),
				[One] => fw_win::ctxmenu::show_for_one(Owner, One, (Pt.x, Pt.y), false, &[]),
				Many => fw_win::ctxmenu::show_for_items(Owner, Many, (Pt.x, Pt.y), false, &[]),
			};
			let _ = Tx.send(R.map_err(|E| format!("{E:#}")));
		});
		Cx.spawn(async move |This, Cx| {
			match Rx.await {
				Ok(Ok(fw_win::ctxmenu::MenuOutcome::Dismissed)) | Err(_) => {}
				Ok(Ok(_)) => {
					let _ = This.update(Cx, |V, Cx| V.refresh(Cx));
				}
				Ok(Err(E)) => log::info!("shell folder menu: {E}"),
			}
		})
		.detach();

	}
}

pub fn copy_ftp(Cx: &mut gpui::App, Items: Vec<(String, bool)>, Cut: bool) {

	if Items.is_empty() {
		return;
	}
	let (Tx, Rx) = std::sync::mpsc::channel();
	fw_win::sta::run(move |Owner| {
		if let Err(E) = fw_win::clipboard::clear(Owner) {
			log::warn!("clipboard: {E:#}");
		}
		let _ = Tx.send(fw_win::clipboard::sequence());
	});
	let Names = Items.iter().map(|(U, _)| U.rsplit('/').next().unwrap_or_default()).collect::<Vec<_>>().join(", ");
	let Title = format!("{} {}", t!("Cihazdan kopyalanıyor:"), Names);
	let pending = crate::archive_view::Pending::begin();
	crate::status_center::start(Cx, Title, move |_| {
		let _pending = pending;
		let Seq = Rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(0);
		let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
		let Dest = crate::archive_view::temp_root().join(format!("ftp-{Stamp:x}"));
		std::fs::create_dir_all(&Dest)?;
		let mut Real = Vec::new();
		let mut Fetched = Vec::new();
		let mut Whole = Vec::new();
		let mut NotHere: Vec<String> = Vec::new();
		let Moved = Arc::new(AtomicBool::new(false));
		if Cut && Seq != 0 && Items.iter().all(|(U, _)| fw_win::sftp::is_sftp(Path::new(U))) {
			let Urls = Items.iter().map(|(U, _)| U.clone()).collect();
			pending_cuts().lock().unwrap().push(PendingCut { urls: Urls, seq: Seq, moved: Moved.clone() });
		}
		let Stop = || Moved.load(Ordering::SeqCst);
		let mut Failed = None;
		for (Url, IsDir) in &Items {
			match fw_win::remote::download_checked(Url, *IsDir, &Dest, &Stop) {
				Ok(F) => {
					if F.left_out.is_empty() {
						Whole.push((Url.clone(), *IsDir));
					}
					NotHere.extend(F.left_out);
					Fetched.push(Url.clone());
					Real.push(F.path);
				}
				Err(E) if matches!(E.kind(), std::io::ErrorKind::InvalidInput | std::io::ErrorKind::AlreadyExists) => NotHere.push(E.to_string()),
				Err(E) => {
					Failed = Some(E);
					break;
				}
			}
		}
		pending_cuts().lock().unwrap().retain(|c| !Arc::ptr_eq(&c.moved, &Moved));
		if Stop() {
			let _ = std::fs::remove_dir_all(&Dest);
			return Ok(true);
		}
		if let Some(E) = Failed {
			return Err(E.into());
		}
		let Left = (!NotHere.is_empty()).then(|| {
			let What = if Cut { t!("Not copied, left on the server:") } else { t!("Not copied:") };
			anyhow::anyhow!("{What} {}", NotHere.join(", "))
		});
		if Real.is_empty() {
			return Err(Left.unwrap_or_else(|| anyhow::anyhow!("clipboard")));
		}
		if fw_win::clipboard::sequence() != Seq {
			return Ok(true);
		}
		let Kind = if Cut { fw_win::fileops::Transfer::Move } else { fw_win::fileops::Transfer::Copy };
		let (Tx, Rx) = std::sync::mpsc::channel();
		let OnClip = Real.clone();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::set_files(Owner, &OnClip, Kind).map(|()| {
				if Kind == fw_win::fileops::Transfer::Copy {
					crate::archive_view::mark_on_clipboard(&OnClip);
				}
				fw_win::clipboard::sequence()
			}));
		});
		let Ours = Rx.recv().map_err(|_| anyhow::anyhow!("clipboard"))??;
		if Cut {
			if Fetched.iter().all(|U| fw_win::sftp::is_sftp(Path::new(U))) {
				server_cuts().lock().unwrap().push(ServerCut { copies: Real.clone(), urls: Fetched, moved: Moved.clone() });
			}
			std::thread::spawn(move || {
				let Copies = Real.clone();
				let Flag = Moved.clone();
				delete_once_moved(Real, Ours, move || {
					if Flag.load(Ordering::SeqCst) {
						return Ok(());
					}
					for (Url, IsDir) in &Whole {
						fw_win::remote::delete(Url, *IsDir)?;
					}
					Ok(())
				});
				server_cuts().lock().unwrap().retain(|c| c.copies != Copies);
			});
		}
		Left.map_or(Ok(true), Err)
	});

}

struct PendingCut {
	urls: Vec<String>,
	seq: u32,
	moved: Arc<AtomicBool>,
}

fn pending_cuts() -> &'static Mutex<Vec<PendingCut>> {

	static CUTS: OnceLock<Mutex<Vec<PendingCut>>> = OnceLock::new();
	CUTS.get_or_init(Default::default)

}

pub fn take_pending_server_cut(DirUrl: &str) -> Option<Vec<String>> {

	let Now = fw_win::clipboard::sequence();
	let mut Cuts = pending_cuts().lock().unwrap();
	let I = Cuts.iter().position(|c| c.seq == Now && !c.moved.load(Ordering::SeqCst) && c.urls.iter().all(|U| fw_win::sftp::same_server(U, DirUrl)))?;
	let Cut = Cuts.remove(I);
	Cut.moved.store(true, Ordering::SeqCst);
	Some(Cut.urls)

}

struct ServerCut {
	copies: Vec<PathBuf>,
	urls: Vec<String>,
	moved: Arc<AtomicBool>,
}

fn server_cuts() -> &'static Mutex<Vec<ServerCut>> {

	static CUTS: OnceLock<Mutex<Vec<ServerCut>>> = OnceLock::new();
	CUTS.get_or_init(Default::default)

}

pub fn take_server_cut(Pasted: &[PathBuf], DirUrl: &str) -> Option<Vec<String>> {

	let Cuts = server_cuts().lock().unwrap();
	let Cut = Cuts.iter().find(|c| {
		c.copies.len() == Pasted.len()
			&& c.copies.iter().all(|P| Pasted.contains(P))
			&& c.urls.iter().all(|U| fw_win::sftp::same_server(U, DirUrl))
			&& !c.moved.load(Ordering::SeqCst)
	})?;
	Cut.moved.store(true, Ordering::SeqCst);
	Some(Cut.urls.clone())

}

fn delete_once_moved(Copies: Vec<PathBuf>, Ours: u32, DeleteOriginals: impl FnOnce() -> anyhow::Result<()>) {

	let Some(Mark) = Copies.first().and_then(|P| P.parent()).map(|D| D.join(crate::archive_view::CUT_WAITS)) else { return };
	if let Err(E) = std::fs::OpenOptions::new().write(true).create_new(true).open(&Mark) {
		log::warn!("move: the originals stay, the copies could not be marked: {E}");
		return;
	}
	wait_for_paste(&Copies, Ours, &Mark, DeleteOriginals);
	let _ = std::fs::remove_file(&Mark);

}

fn wait_for_paste(Copies: &[PathBuf], Ours: u32, Mark: &Path, DeleteOriginals: impl FnOnce() -> anyhow::Result<()>) {

	let Until = std::time::Instant::now() + std::time::Duration::from_secs(3600);
	while std::time::Instant::now() < Until {
		std::thread::sleep(std::time::Duration::from_secs(2));
		if Copies.iter().all(|P| !P.exists()) {
			std::thread::sleep(std::time::Duration::from_secs(1));
			if !Mark.exists() {
				log::warn!("move: the originals stay, the copies were cleaned up and not pasted");
				return;
			}
			if let Err(E) = DeleteOriginals() {
				log::warn!("move: deleting the originals: {E:#}");
			}
			return;
		}
		let Seq = fw_win::clipboard::sequence();
		if Seq != Ours && Copies.iter().all(|P| P.exists()) && !fw_win::clipboard::has_files() {
			return;
		}
	}

}

fn copy_to_temp(Items: &[ShellChild]) -> anyhow::Result<Vec<PathBuf>> {

	let mut Out: Vec<PathBuf> = Items.iter().filter_map(|c| c.fs_path.clone()).collect();
	let VirtualItems: Vec<String> = Items.iter().filter(|c| c.fs_path.is_none()).map(|c| c.parsing.clone()).collect();
	if VirtualItems.is_empty() {
		return Ok(Out);
	}
	let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
	let Dest = crate::archive_view::temp_root().join(format!("cihaz-{Stamp:x}"));
	std::fs::create_dir_all(&Dest)?;
	if !fw_win::shellfolder::copy_out(&VirtualItems, &Dest)? {
		return Ok(Vec::new());
	}
	for E in std::fs::read_dir(&Dest)? {
		Out.push(E?.path());
	}
	Ok(Out)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_cut_still_coming_down_is_moved_by_a_paste_on_its_own_server_only() {

		let Now = fw_win::clipboard::sequence();
		let Moved = Arc::new(AtomicBool::new(false));
		let Stale = Arc::new(AtomicBool::new(false));
		let Urls = vec!["sftp://me@pending-test/a/big".to_string()];
		pending_cuts().lock().unwrap().push(PendingCut { urls: vec!["sftp://me@stale-test/x".into()], seq: Now.wrapping_add(1), moved: Stale.clone() });
		pending_cuts().lock().unwrap().push(PendingCut { urls: Urls.clone(), seq: Now, moved: Moved.clone() });
		assert_eq!(take_pending_server_cut("sftp://me@stale-test/y"), None, "something was copied since that cut");
		assert_eq!(take_pending_server_cut("sftp://me@other-test/b"), None, "another server");
		assert!(!Moved.load(Ordering::SeqCst));
		assert_eq!(take_pending_server_cut("sftp://me@pending-test/b"), Some(Urls), "its own server");
		assert!(Moved.load(Ordering::SeqCst), "the download is told to stop");
		assert_eq!(take_pending_server_cut("sftp://me@pending-test/b"), None, "taken once");
		pending_cuts().lock().unwrap().retain(|c| !Arc::ptr_eq(&c.moved, &Stale));
		assert!(!Stale.load(Ordering::SeqCst));

	}

	#[test]
	fn only_a_paste_deletes_the_originals_of_a_cut() {

		let Base = std::env::temp_dir().join(format!("fw-shellview-cut-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let OriginalsDeleted = |Name: &str, Take: &dyn Fn(&Path)| {
			let Dir = Base.join(Name);
			std::fs::create_dir_all(&Dir).unwrap();
			let Copies = vec![Dir.join("one.bin"), Dir.join("two.bin")];
			for c in &Copies {
				std::fs::write(c, b"x").unwrap();
			}
			let Deleted = AtomicBool::new(false);
			std::thread::scope(|S| {
				S.spawn(|| {
					delete_once_moved(Copies.clone(), 0, || {
						Deleted.store(true, Ordering::SeqCst);
						Ok(())
					})
				});
				while !Dir.join(crate::archive_view::CUT_WAITS).exists() {
					std::thread::sleep(std::time::Duration::from_millis(5));
				}
				Take(&Dir);
			});
			assert!(!Dir.join(crate::archive_view::CUT_WAITS).exists(), "{Name}: the mark goes with the wait");
			Deleted.load(Ordering::SeqCst)
		};
		let Paste = |Dir: &Path| {
			for N in ["one.bin", "two.bin"] {
				std::fs::rename(Dir.join(N), Base.join(N)).unwrap();
			}
		};
		assert!(OriginalsDeleted("pasted", &Paste));
		assert!(!OriginalsDeleted("folder cleaned", &|Dir| std::fs::remove_dir_all(Dir).unwrap()));
		assert!(!OriginalsDeleted("files cleaned", &|Dir| {
			for e in std::fs::read_dir(Dir).unwrap() {
				std::fs::remove_file(e.unwrap().path()).unwrap();
			}
		}));
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn items_without_a_path_become_real_files() {

		if fw_win::engine_guard::not_run_without_shell("items_without_a_path_become_real_files") {
			return;
		}
		let Dir = std::env::temp_dir().join(format!("fw-shellview-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Src = Dir.join("note.txt");
		std::fs::write(&Src, b"abc").unwrap();
		let Zip = Dir.join("t.zip");
		let IsOk = std::process::Command::new("powershell")
			.args(["-NoProfile", "-Command", &format!("Compress-Archive -Path '{}' -DestinationPath '{}'", Src.display(), Zip.display())])
			.status()
			.unwrap()
			.success();
		assert!(IsOk);
		let mut Kids = Vec::new();
		fw_win::shellfolder::list(&Zip.to_string_lossy(), &|| false, &mut |B| Kids.extend(B)).unwrap();
		let OnDisk = ShellChild { name: "x".into(), parsing: Src.to_string_lossy().into(), is_folder: false, fs_path: Some(Src.clone()), size: None, modified_ms: None, created_ms: None };
		Kids.push(OnDisk);
		let Real = copy_to_temp(&Kids).unwrap();
		assert_eq!(Real.len(), 2, "{Real:?}");
		assert!(Real.iter().all(|P| P.is_file()), "{Real:?}");
		assert!(Real.contains(&Src));
		let Copy = Real.iter().find(|P| **P != Src).unwrap();
		assert_eq!(std::fs::read(Copy).unwrap(), b"abc");
		let _ = std::fs::remove_dir_all(Copy.parent().unwrap());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
