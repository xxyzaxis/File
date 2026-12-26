use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::Shell::{
	COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_REQUIRES_ELEVATION, COPYENGINE_E_USER_CANCELLED, FILEOPERATION_FLAGS, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI,
	FOF_RENAMEONCOLLISION, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOFX_SHOWELEVATIONPROMPT, FileOperation, IFileOperation,
	IShellItem, IShellItemArray, SHCreateItemFromParsingName,
};
use windows::core::PCWSTR;

use crate::engine_guard::{self as guard, Life, NoShellEngine, Op, Plan};
use crate::shell::ensure_com;
use crate::wide::wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
	Copy,
	Move,
}

fn item(P: &Path) -> anyhow::Result<IShellItem> {

	let W = crate::wide::shell_name(P);
	match unsafe { SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None) } {
		Ok(item) => Ok(item),
		Err(_) if crate::shellfolder::is_namespace_name(&P.to_string_lossy()) => crate::shellfolder::bind(&P.to_string_lossy()),
		Err(E) => Err(E.into()),
	}

}

pub(crate) fn dialog_owner() -> Option<windows::Win32::Foundation::HWND> {

	let Owner = DIALOG_OWNER.load(std::sync::atomic::Ordering::Relaxed);
	if Owner == 0 {
		return None;
	}
	let Hwnd = windows::Win32::Foundation::HWND(Owner as *mut _);
	unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(Hwnd)) }.as_bool().then_some(Hwnd)

}

pub(crate) fn new_op(Flags: u32) -> anyhow::Result<IFileOperation> {

	let Op = ownerless_op(Flags)?;
	if let Some(Hwnd) = dialog_owner() {
		let _ = unsafe { Op.SetOwnerWindow(Hwnd) };
	}
	Ok(Op)

}

fn ownerless_op(Flags: u32) -> anyhow::Result<IFileOperation> {

	ensure_com();
	let Op: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL)? };
	unsafe { Op.SetOperationFlags(FILEOPERATION_FLAGS(Flags))? };
	Ok(Op)

}

static DIALOG_OWNER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn set_dialog_owner(Hwnd: isize) {
	DIALOG_OWNER.store(Hwnd, std::sync::atomic::Ordering::Relaxed);
}

fn quiet_tracker() -> Arc<Tracker> {
	Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))))
}

fn engine<T: Send + 'static>(Op: Op, Job: impl FnOnce(Arc<Life>) -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {

	let Life = Life::new();
	let Seen = Life.clone();
	guard::supervise(Op, Life, move || Job(Seen))

}

fn needs_shell(Op: Op) -> anyhow::Result<()> {
	match guard::plan(Op, guard::shell_present()) {
		Plan::Refuse => Err(NoShellEngine { op: Op }.into()),
		_ => Ok(()),
	}
}

pub fn copy_quietly(Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<()> {
	shell_copy_by(Sources, DestDir, || ownerless_op(windows::Win32::UI::Shell::FOF_NO_UI.0 as u32))
}

pub fn shell_copy(Sources: &[PathBuf], DestDir: &Path, Flags: u32) -> anyhow::Result<()> {
	shell_copy_by(Sources, DestDir, move || new_op(Flags))
}

fn shell_copy_by(Sources: &[PathBuf], DestDir: &Path, Make: impl FnOnce() -> anyhow::Result<IFileOperation> + Send + 'static) -> anyhow::Result<()> {

	needs_shell(Op::Copy)?;
	let (Sources, DestDir) = (Sources.to_vec(), DestDir.to_path_buf());
	engine(Op::Copy, move |Life| {
		let Op = Make()?;
		let Dest = item(&DestDir)?;
		for S in &Sources {
			let It = item(S)?;
			Life.beat();
			unsafe { Op.CopyItem(&It, &Dest, PCWSTR::null(), None)? };
		}
		anyhow::ensure!(perform_tracked(&Op, quiet_tracker(), Life)?, "the copy was aborted");
		Ok(())
	})

}

pub fn shell_delete_quiet(Paths: &[PathBuf], Recycle: bool) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {

	use windows::Win32::UI::Shell::FOF_NO_UI;
	let OpKind = if Recycle { Op::RecycleDelete } else { Op::PermanentDelete };
	needs_shell(OpKind)?;
	let Flags = FOF_NO_UI.0 as u32 | if Recycle { FOF_ALLOWUNDO.0 as u32 | FOFX_RECYCLEONDELETE.0 } else { 0 };
	let Paths = Paths.to_vec();
	let Tracker = quiet_tracker();
	let t = Tracker.clone();
	engine(OpKind, move |Life| {
		let Op = new_op(Flags)?;
		for P in &Paths {
			unsafe { Op.DeleteItem(&item(P)?, None)? };
			Life.beat();
		}
		anyhow::ensure!(perform_tracked(&Op, t, Life)?, "the delete was aborted");
		Ok(())
	})?;
	let Done = Tracker.results.lock().unwrap().clone();
	Ok(Done)

}

pub fn shell_move_quiet(Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::FOF_NO_UI;
	needs_shell(Op::Move)?;
	let (Sources, DestDir) = (Sources.to_vec(), DestDir.to_path_buf());
	engine(Op::Move, move |Life| {
		let Op = new_op(FOF_NO_UI.0 as u32 | FOF_NOCONFIRMMKDIR.0 as u32)?;
		let Dest = item(&DestDir)?;
		for S in &Sources {
			let It = item(S)?;
			Life.beat();
			unsafe { Op.MoveItem(&It, &Dest, PCWSTR::null(), None)? };
		}
		anyhow::ensure!(perform_tracked(&Op, quiet_tracker(), Life)?, "the move was aborted");
		Ok(())
	})

}

pub fn transfer(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<bool> {

	let SameDir = Sources.iter().all(|S| S.parent() == Some(DestDir));
	if Kind == Transfer::Move && SameDir {
		return Ok(true);
	}
	let mut Flags = FOF_ALLOWUNDO.0 as u32 | FOF_NOCONFIRMMKDIR.0 as u32 | FOFX_ADDUNDORECORD.0;
	if SameDir {
		Flags |= FOF_RENAMEONCOLLISION.0 as u32;
	}
	transfer_through_engine(Kind, Sources, DestDir, Flags, quiet_tracker())

}

fn transfer_through_engine(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Flags: u32, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {

	let OpKind = if Kind == Transfer::Copy { Op::Copy } else { Op::Move };
	needs_shell(OpKind)?;
	let Names = Tracker.names.lock().unwrap().clone();
	let Run = move |Sources: &[PathBuf], Extra: u32, Tracker: Arc<Tracker>| {
		let (Sources, DestDir, Names) = (Sources.to_vec(), DestDir.to_path_buf(), Names.clone());
		engine(OpKind, move |Life| {
			let Op = new_op(Flags | Extra)?;
			let Dest = item(&DestDir)?;
			for S in &Sources {
				if stopped_while_preparing(&Tracker, &Life) {
					return Ok(false);
				}
				let It = item(S)?;
				Life.beat();
				let Name = Names.get(S).map(|N| windows::core::HSTRING::from(N.as_os_str()));
				let Name = Name.as_ref().map_or(PCWSTR::null(), |N| PCWSTR(N.as_ptr()));
				unsafe {
					match Kind {
						Transfer::Copy => Op.CopyItem(&It, &Dest, Name, None)?,
						Transfer::Move => Op.MoveItem(&It, &Dest, Name, None)?,
					}
				}
			}
			perform_tracked(&Op, Tracker, Life)
		})
	};
	match Kind {
		Transfer::Move if Tracker.in_use.is_some() => quietly(Sources.to_vec(), Held::Move, 0, Tracker, Run),
		_ => Run(Sources, 0, Tracker),
	}

}

fn stopped_while_preparing(Tracker: &Tracker, Life: &Life) -> bool {

	while Tracker.paused.load(Ordering::Relaxed) && !Tracker.cancel.load(Ordering::Relaxed) {
		Life.beat();
		std::thread::sleep(std::time::Duration::from_millis(100));
	}
	Tracker.cancel.load(Ordering::Relaxed)

}

fn declined(Hr: HRESULT) -> bool {
	Hr == ERROR_CANCELLED.to_hresult() || Hr == COPYENGINE_E_USER_CANCELLED
}

pub(crate) fn needs_rights(Hr: HRESULT) -> bool {
	Hr == COPYENGINE_E_ACCESS_DENIED_SRC
		|| Hr == COPYENGINE_E_ACCESS_DENIED_DEST
		|| Hr == COPYENGINE_E_REQUIRES_ELEVATION
		|| Hr == HRESULT(0x80070005_u32 as i32)
		|| Hr == HRESULT(0x800702E4_u32 as i32)
}

pub(crate) struct DeleteArrayPass {
	pub aborted: bool,
	pub failures: Vec<HRESULT>,
	pub perform_err: Option<windows::core::Error>,
}

pub(crate) fn delete_array_pass(Items: &IShellItemArray, Flags: u32) -> anyhow::Result<DeleteArrayPass> {

	let Op = new_op(Flags)?;
	let Tracker = quiet_tracker();
	let Life = Life::new();
	let Sink: IFileOperationProgressSink = Sink { tracker: Tracker.clone(), last: std::sync::Mutex::new((0, 0)), life: Life }.into();
	let Cookie = unsafe { Op.Advise(&Sink)? };
	let Res = (|| -> anyhow::Result<DeleteArrayPass> {
		unsafe { Op.DeleteItems(Items)? };
		let PerformRes = unsafe { Op.PerformOperations() };
		let Aborted = unsafe { Op.GetAnyOperationsAborted() }.map(|B| B.as_bool()).unwrap_or(false);
		let mut Failures: Vec<HRESULT> = Tracker.failures.lock().unwrap().iter().map(|(H, _)| *H).collect();
		let PerformErr = match PerformRes {
			Ok(()) => None,
			Err(E) => {
				if !Failures.contains(&E.code()) {
					Failures.push(E.code());
				}
				Some(E)
			}
		};
		Ok(DeleteArrayPass { aborted: Aborted, failures: Failures, perform_err: PerformErr })
	})();
	unsafe {
		let _ = Op.Unadvise(Cookie);
	}
	Res

}

fn final_after_quiet(Aborted: bool, Failures: &[HRESULT]) -> bool {

	if Failures.iter().any(|H| declined(*H)) {
		return true;
	}
	Aborted && !Failures.iter().any(|H| needs_rights(*H) || in_use(*H))

}

fn quietly(
	mut Items: Vec<PathBuf>,
	Held: Held,
	RetryExtra: u32,
	Tracker: Arc<Tracker>,
	Run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {

	let mut QuietTries = 0;
	loop {
		Tracker.failures.lock().unwrap().clear();
		let R = Run(&Items, FOF_NOERRORUI.0 as u32, Tracker.clone());
		let Failures = std::mem::take(&mut *Tracker.failures.lock().unwrap());
		if Failures.is_empty() || Tracker.cancel.load(Ordering::Relaxed) {
			return R;
		}
		let Codes: Vec<HRESULT> = Failures.iter().map(|(H, _)| *H).collect();
		if final_after_quiet(matches!(&R, Ok(false)), &Codes) {
			if matches!(&R, Ok(false)) && !Codes.iter().any(|H| declined(*H)) {
				let (Hr, item) = &Failures[0];
				log::warn!("{Held:?}: the engine gave up: {} failure(s) {:?}", Failures.len(), Codes);
				let E = anyhow::Error::from(windows::core::Error::from_hresult(*Hr));
				return Err(match item.as_ref().and_then(|P| P.file_name()) {
					Some(Name) => E.context(Name.to_string_lossy().into_owned()),
					None => E,
				});
			}
			return R;
		}
		let Left: Vec<PathBuf> = Items.iter().filter(|P| std::fs::symlink_metadata(P).is_ok()).cloned().collect();
		log::info!("{Held:?}: {} failure(s) {:?}, {} item(s) left", Failures.len(), Failures.iter().map(|(H, _)| H.0).collect::<Vec<_>>(), Left.len());
		if Left.is_empty() {
			return R;
		}
		if Failures.iter().any(|(H, _)| in_use(*H)) {
			if let Some(Ask) = &Tracker.in_use {
				if QuietTries < 3u64 {
					QuietTries += 1;
					std::thread::sleep(std::time::Duration::from_millis(250 * QuietTries));
					Items = Left;
					continue;
				}
				if Ask(&Left, Held) {
					Items = Left;
					continue;
				}
				if Tracker.cancel.load(Ordering::Relaxed) {
					return Ok(false);
				}
				return Err(HeldSkipped { held: Held, left: Left }.into());
			}
		}
		return Run(&Left, RetryExtra, Tracker);
	}

}

fn recycle_flags() -> u32 {
	FOF_ALLOWUNDO.0 as u32 | FOFX_RECYCLEONDELETE.0 | FOFX_ADDUNDORECORD.0 | FOF_NOCONFIRMATION.0 as u32
}

enum Pass {
	Done(bool),
	Refused,
}

fn recycle_what_fits(
	Paths: &[PathBuf],
	Pass: &mut dyn FnMut(&[PathBuf]) -> anyhow::Result<Pass>,
	NoBin: &dyn Fn(&Path) -> bool,
	There: &dyn Fn(&Path) -> bool,
	Spared: &mut Vec<PathBuf>,
) -> anyhow::Result<bool> {

	fn halves(Items: Vec<PathBuf>, Refused: bool, Pass: &mut dyn FnMut(&[PathBuf]) -> anyhow::Result<Pass>, There: &dyn Fn(&Path) -> bool, Spared: &mut Vec<PathBuf>) -> anyhow::Result<bool> {

		if Items.is_empty() {
			return Ok(true);
		}
		if !Refused {
			match Pass(&Items)? {
				Pass::Done(IsOk) => return Ok(IsOk),
				Pass::Refused => {}
			}
		}
		let mut Still: Vec<PathBuf> = Items.into_iter().filter(|P| There(P)).collect();
		if Still.len() <= 1 {
			Spared.extend(Still);
			return Ok(true);
		}
		let Second = Still.split_off(Still.len() / 2);
		Ok(halves(Still, false, Pass, There, Spared)? && halves(Second, false, Pass, There, Spared)?)

	}
	if Paths.is_empty() {
		return Ok(true);
	}
	match Pass(Paths)? {
		Pass::Done(IsOk) => return Ok(IsOk),
		Pass::Refused => {}
	}
	let (Without, Rest): (Vec<PathBuf>, Vec<PathBuf>) = Paths.iter().filter(|P| There(P)).cloned().partition(|P| NoBin(P));
	let Refused = Without.is_empty();
	Spared.extend(Without);
	halves(Rest, Refused, Pass, There, Spared)

}

fn recycle_asking(Paths: &[PathBuf], Tracker: &Arc<Tracker>, Run: impl Fn(&[PathBuf], bool) -> anyhow::Result<bool>) -> anyhow::Result<bool> {

	let (TooLarge, Fits): (Vec<PathBuf>, Vec<PathBuf>) = Paths.iter().cloned().partition(|P| too_large_for_bin(P));
	if !TooLarge.is_empty() {
		log::info!("recycle: {} item(s) larger than the Recycle Bin takes are asked about before anything is deleted", TooLarge.len());
	}
	let mut Spared: Vec<PathBuf> = TooLarge;
	Tracker.spare_unrecyclable.store(true, Ordering::Relaxed);
	let Result = recycle_what_fits(
		&Fits,
		&mut |Items: &[PathBuf]| {
			Tracker.unrecyclable.lock().unwrap().clear();
			let R = Run(Items, false);
			if std::mem::take(&mut *Tracker.unrecyclable.lock().unwrap()).is_empty() { R.map(Pass::Done) } else { Ok(Pass::Refused) }
		},
		&|P: &Path| !crate::organize::on_fixed_drive(P) || crate::organize::bin_settings(P).disabled,
		&|P: &Path| P.symlink_metadata().is_ok(),
		&mut Spared,
	);
	Tracker.spare_unrecyclable.store(false, Ordering::Relaxed);
	if Spared.is_empty() || Tracker.cancel.load(Ordering::Relaxed) || !matches!(Result, Ok(true)) {
		return Result;
	}
	Run(&Spared, true)

}

fn too_large_for_bin(P: &Path) -> bool {

	if !crate::organize::on_fixed_drive(P) {
		return false;
	}
	let Settings = crate::organize::bin_settings(P);
	!Settings.disabled && !crate::organize::bin_accepts(Settings, crate::fastrecycle::size_of_parallel(P).0)

}

pub fn delete(Paths: &[PathBuf], Permanent: bool) -> anyhow::Result<bool> {

	let Flags = if Permanent { 0 } else { recycle_flags() };
	delete_through_engine(Paths, Permanent, Flags, quiet_tracker())

}

fn delete_through_engine(Paths: &[PathBuf], Permanent: bool, Flags: u32, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {

	let Rest: Vec<PathBuf>;
	let Paths = if Permanent && Paths.iter().any(|P| device_named(P)) {
		for P in Paths.iter().filter(|P| device_named(P)) {
			remove_device_named(P)?;
			if let Some(Dir) = P.parent() {
				crate::shell::notify_updated(Dir);
			}
		}
		Rest = Paths.iter().filter(|P| !device_named(P)).cloned().collect();
		if Rest.is_empty() {
			return Ok(true);
		}
		&Rest[..]
	} else {
		Paths
	};
	let OpKind = if Permanent { Op::PermanentDelete } else { Op::RecycleDelete };
	if guard::plan(OpKind, guard::shell_present()) == Plan::Own {
		let Threads = crate::fastdelete::threads_for(Paths);
		let Done = crate::fastdelete::delete_without_shell(Paths, Tracker.clone(), Threads)?;
		if !Done && !Tracker.cancel.load(Ordering::Relaxed) {
			return Err(guard::PartlyDone { op: Op::PermanentDelete, left: None }.into());
		}
		return Ok(Done);
	}
	needs_shell(OpKind)?;
	let RunOnce = move |Paths: &[PathBuf], Flags: u32, Tracker: Arc<Tracker>| {
		let Paths = Paths.to_vec();
		engine(OpKind, move |Life| {
			let Op = new_op(Flags)?;
			for P in &Paths {
				if stopped_while_preparing(&Tracker, &Life) {
					return Ok(false);
				}
				unsafe { Op.DeleteItem(&item(P)?, None)? };
				Life.beat();
			}
			perform_tracked(&Op, Tracker, Life)
		})
	};
	let Run = move |Paths: &[PathBuf], Extra: u32, Tracker: Arc<Tracker>| -> anyhow::Result<bool> {
		if Permanent {
			return RunOnce(Paths, Flags | Extra, Tracker);
		}
		recycle_asking(Paths, &Tracker, |Items, Ask| {
			let Flags = if Ask { Flags & !(FOF_NOCONFIRMATION.0 as u32) } else { Flags };
			RunOnce(Items, Flags | Extra, Tracker.clone())
		})
	};
	let Confirm = if Permanent { FOF_NOCONFIRMATION.0 as u32 } else { 0 };
	let Retry = Confirm | FOFX_SHOWELEVATIONPROMPT.0;
	if Tracker.in_use.is_some() { quietly(Paths.to_vec(), Held::Delete, Retry, Tracker, Run) } else { Run(Paths, 0, Tracker) }

}

pub fn device_named(P: &Path) -> bool {

	use windows::Win32::Storage::FileSystem::GetFullPathNameW;
	let W = wide(P);
	let (Dev, Verbatim): (Vec<u16>, Vec<u16>) = (r"\\.\".encode_utf16().collect(), r"\\?\".encode_utf16().collect());
	if !P.is_absolute() || W.starts_with(&Dev) || W.starts_with(&Verbatim) {
		return false;
	}
	let mut Full = [0u16; 16];
	let N = unsafe { GetFullPathNameW(PCWSTR(W.as_ptr()), Some(&mut Full), None) } as usize;
	N > 0 && N < Full.len() && Full.starts_with(&Dev)

}

fn remove_device_named(P: &Path) -> std::io::Result<()> {

	use std::os::windows::ffi::OsStringExt;
	let mut W = crate::wide::long_path(P);
	W.pop();
	let P = PathBuf::from(std::ffi::OsString::from_wide(&W));
	if std::fs::symlink_metadata(&P)?.is_dir() { std::fs::remove_dir_all(&P) } else { std::fs::remove_file(&P) }

}

pub fn rename(path: &Path, NewName: &str) -> anyhow::Result<bool> {

	if guard::plan(Op::Rename, guard::shell_present()) == Plan::Own {
		let To = path.with_file_name(NewName);
		log::info!("rename: no shell window, renaming directly");
		rename_no_replace(path, &To)?;
		return Ok(true);
	}
	let Tracker = quiet_tracker();
	let Quiet = {
		let (path, NewName, Tracker) = (path.to_path_buf(), NewName.to_string(), Tracker.clone());
		engine(Op::Rename, move |Life| rename_op(&path, &NewName, FOF_NOERRORUI.0 as u32, Tracker, Life))
	};
	let Failures = Tracker.failures.lock().unwrap().clone();
	log::debug!("rename: quiet try {Quiet:?}, failures {Failures:?}");
	match Quiet {
		Ok(true) if Failures.is_empty() => Ok(true),
		Err(E) if Failures.iter().any(|(H, _)| in_use(*H)) || E.downcast_ref::<windows::core::Error>().is_some_and(|W| in_use(W.code())) => Err(InUse.into()),
		_ if Failures.iter().any(|(H, _)| in_use(*H)) => Err(InUse.into()),
		Ok(false) if Failures.is_empty() => Ok(false),
		_ => {
			let (path, NewName) = (path.to_path_buf(), NewName.to_string());
			engine(Op::Rename, move |Life| rename_op(&path, &NewName, 0, quiet_tracker(), Life))
		}
	}

}

fn rename_op(path: &Path, NewName: &str, Extra: u32, Tracker: Arc<Tracker>, Life: Arc<Life>) -> anyhow::Result<bool> {

	let Op = new_op(FOF_ALLOWUNDO.0 as u32 | FOFX_ADDUNDORECORD.0 | FOF_SILENT.0 as u32 | Extra)?;
	let W = wide(NewName);
	unsafe { Op.RenameItem(&item(path)?, PCWSTR(W.as_ptr()), None)? };
	perform_tracked(&Op, Tracker, Life)

}

#[derive(Debug)]
pub struct InUse;

impl std::fmt::Display for InUse {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("the item is open in another program")
	}
}

impl std::error::Error for InUse {}

pub fn in_use(Hr: HRESULT) -> bool {

	use windows::Win32::UI::Shell::{COPYENGINE_E_SHARING_VIOLATION_DEST, COPYENGINE_E_SHARING_VIOLATION_SRC};
	const SHARING_VIOLATION: HRESULT = HRESULT(0x80070020_u32 as i32);
	const LOCK_VIOLATION: HRESULT = HRESULT(0x80070021_u32 as i32);
	[SHARING_VIOLATION, LOCK_VIOLATION, COPYENGINE_E_SHARING_VIOLATION_SRC, COPYENGINE_E_SHARING_VIOLATION_DEST].contains(&Hr)

}

pub fn rename_no_replace(From: &Path, To: &Path) -> std::io::Result<()> {

	use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
	let (a, B) = (crate::wide::long_path(From), crate::wide::long_path(To));
	unsafe { MoveFileExW(PCWSTR(a.as_ptr()), PCWSTR(B.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(|E| std::io::Error::from_raw_os_error(E.code().0 & 0xFFFF))

}

pub fn new_folder(Dir: &Path, Name: &str) -> anyhow::Result<PathBuf> {

	let P = unique_name(Dir, Name, "");
	match std::fs::create_dir(&P) {
		Err(E) if E.kind() == std::io::ErrorKind::PermissionDenied => new_item_by_shell(&P, true)?,
		Err(E) if crate::protected::refused(Dir, &E) => return Err(crate::protected::Blocked.into()),
		R => R?,
	}
	Ok(P)

}

pub fn new_text_file(Dir: &Path, Name: &str) -> anyhow::Result<PathBuf> {

	let P = unique_name(Dir, Name, ".txt");
	match std::fs::OpenOptions::new().write(true).create_new(true).open(&P) {
		Err(E) if E.kind() == std::io::ErrorKind::PermissionDenied => new_item_by_shell(&P, false)?,
		Err(E) if crate::protected::refused(Dir, &E) => return Err(crate::protected::Blocked.into()),
		R => drop(R?),
	}
	Ok(P)

}

fn new_item_by_shell(P: &Path, Folder: bool) -> anyhow::Result<()> {

	use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
	needs_shell(Op::Copy)?;
	let Dir = P.parent().ok_or_else(|| anyhow::anyhow!("no parent folder"))?.to_path_buf();
	let Name = wide(P.file_name().unwrap_or_default());
	let Target = P.to_path_buf();
	engine(Op::Copy, move |Life| {
		let Op = new_op(FOF_NOCONFIRMMKDIR.0 as u32)?;
		let Attrs = if Folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
		unsafe { Op.NewItem(&item(&Dir)?, Attrs.0, PCWSTR(Name.as_ptr()), PCWSTR::null(), None)? };
		anyhow::ensure!(perform_tracked(&Op, quiet_tracker(), Life)?, "making the new item was cancelled");
		anyhow::ensure!(Target.exists(), "the new item was not made");
		Ok(())
	})

}

pub fn new_folder_in_shell(Parsing: &str, Name: &str) -> anyhow::Result<bool> {

	use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
	needs_shell(Op::Copy)?;
	let Dir = PathBuf::from(Parsing);
	let Name = wide(std::ffi::OsStr::new(Name));
	engine(Op::Copy, move |Life| {
		let Op = new_op(FOF_NOCONFIRMMKDIR.0 as u32)?;
		unsafe { Op.NewItem(&item(&Dir)?, FILE_ATTRIBUTE_DIRECTORY.0, PCWSTR(Name.as_ptr()), PCWSTR::null(), None)? };
		perform_tracked(&Op, quiet_tracker(), Life)
	})

}

pub fn unique_name(Dir: &Path, Stem: &str, Ext: &str) -> PathBuf {

	let First = Dir.join(format!("{Stem}{Ext}"));
	if !First.exists() {
		return First;
	}
	(2..)
		.map(|I| Dir.join(format!("{Stem} ({I}){Ext}")))
		.find(|P| !P.exists())
		.unwrap()

}

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::UI::Shell::{FOF_SILENT, IFileOperationProgressSink, IFileOperationProgressSink_Impl, SIGDN_NORMALDISPLAY};
use windows_core::{HRESULT, Ref, implement};

#[derive(Default)]
pub struct ByteProgress {
	done: std::sync::atomic::AtomicU64,
	total: std::sync::atomic::AtomicU64,
	speed: std::sync::atomic::AtomicU64,
	speed_reported: std::sync::atomic::AtomicBool,
}

impl ByteProgress {
	pub fn set(&self, Done: u64, Total: u64) {

		self.total.store(Total, std::sync::atomic::Ordering::Relaxed);
		self.done.store(Done.min(Total), std::sync::atomic::Ordering::Relaxed);

	}

	pub fn get(&self) -> (u64, u64) {

		let Done = self.done.load(std::sync::atomic::Ordering::Relaxed);
		let Total = self.total.load(std::sync::atomic::Ordering::Relaxed);
		(Done.min(Total), Total)

	}

	pub fn report_speed(&self, Speed: u64) {

		self.speed.store(Speed, std::sync::atomic::Ordering::Relaxed);
		self.speed_reported.store(true, std::sync::atomic::Ordering::Relaxed);

	}

	pub fn reported_speed(&self) -> Option<u64> {
		self.speed_reported.load(std::sync::atomic::Ordering::Relaxed).then(|| self.speed.load(std::sync::atomic::Ordering::Relaxed))
	}
}

pub type Names = std::collections::HashMap<PathBuf, std::ffi::OsString>;

pub struct Tracker {
	pub bytes: Arc<ByteProgress>,
	pub on_progress: Box<dyn Fn(u32, u32, Option<String>) + Send + Sync>,
	pub cancel: Arc<AtomicBool>,
	pub results: std::sync::Mutex<Vec<(PathBuf, PathBuf)>>,
	pub paused: Arc<AtomicBool>,
	pub limit: std::sync::atomic::AtomicU64,
	pub verify: std::sync::atomic::AtomicU8,
	#[allow(clippy::type_complexity)]
	pub ask: Option<Box<dyn Fn(&[crate::fastcopy::Conflict]) -> Option<Vec<crate::fastcopy::Resolve>> + Send + Sync>>,
	pub failures: std::sync::Mutex<Vec<(HRESULT, Option<PathBuf>)>>,
	pub in_use: Option<Box<dyn Fn(&[PathBuf], Held) -> bool + Send + Sync>>,
	pub no_room: Option<Box<dyn Fn(&Path, u64, u64) -> NoRoom + Send + Sync>>,
	pub retitle: Option<Box<dyn Fn(String) + Send + Sync>>,
	pub spare_unrecyclable: AtomicBool,
	pub unrecyclable: std::sync::Mutex<Vec<PathBuf>>,
	pub names: std::sync::Mutex<Names>,
}

#[derive(Debug, Clone)]
pub struct HeldSkipped {
	pub held: Held,
	pub left: Vec<PathBuf>,
}

impl std::fmt::Display for HeldSkipped {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {

		let Verb = if self.held == Held::Delete { "deleted" } else { "moved" };
		write!(F, "{} item(s) skipped because another program has them open; the rest was {Verb}", self.left.len())

	}
}

impl std::error::Error for HeldSkipped {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
	Delete,
	Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoRoom {
	Retry,
	Anyway,
	Cancel,
}

impl Tracker {
	pub fn set_verify(&self, V: crate::fastcopy::Verify) {
		self.verify.store(V as u8, Ordering::Relaxed);
	}

	pub fn verify_mode(&self) -> crate::fastcopy::Verify {
		match self.verify.load(Ordering::Relaxed) {
			1 => crate::fastcopy::Verify::Quick,
			2 => crate::fastcopy::Verify::Full,
			_ => crate::fastcopy::Verify::Off,
		}
	}

	pub fn stopped(&self) -> bool {

		while self.paused.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
		self.cancel.load(Ordering::Relaxed)

	}

	pub fn new(OnProgress: Box<dyn Fn(u32, u32, Option<String>) + Send + Sync>, Cancel: Arc<AtomicBool>) -> Self {
		Self {
			bytes: Default::default(),
			on_progress: OnProgress,
			cancel: Cancel,
			results: Default::default(),
			paused: Default::default(),
			limit: Default::default(),
			verify: Default::default(),
			ask: None,
			failures: Default::default(),
			in_use: None,
			no_room: None,
			retitle: None,
			spare_unrecyclable: AtomicBool::new(false),
			unrecyclable: Default::default(),
			names: Default::default(),
		}
	}
}

fn fs_path(Item: Ref<IShellItem>) -> Option<PathBuf> {
	item_path(Item.as_ref()?)
}

fn item_path(It: &IShellItem) -> Option<PathBuf> {
	unsafe {
		let P = It.GetDisplayName(windows::Win32::UI::Shell::SIGDN_FILESYSPATH).ok()?;
		let S = P.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from)
	}
}

#[implement(IFileOperationProgressSink)]
struct Sink {
	tracker: Arc<Tracker>,
	last: std::sync::Mutex<(u32, u32)>,
	life: Arc<Life>,
}

impl Sink {
	fn check(&self) -> windows_core::Result<()> {

		self.life.signal();
		while self.tracker.paused.load(Ordering::Relaxed) && !self.tracker.cancel.load(Ordering::Relaxed) {
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
		if self.tracker.cancel.load(Ordering::Relaxed) { Err(E_ABORT.into()) } else { Ok(()) }

	}
	fn record(&self, Hr: HRESULT, Src: Ref<IShellItem>, Created: Ref<IShellItem>) {

		if Hr.is_err() {
			self.tracker.failures.lock().unwrap().push((Hr, fs_path(Src)));
			return;
		}
		{
			if let (Some(a), Some(B)) = (fs_path(Src), fs_path(Created)) {
				self.tracker.results.lock().unwrap().push((a, B));
			}
		}

	}
	fn item(&self, item: Ref<IShellItem>) {
		if let Some(It) = item.as_ref() {
			if let Ok(Name) = unsafe { It.GetDisplayName(SIGDN_NORMALDISPLAY) } {
				let S = unsafe { Name.to_string().unwrap_or_default() };
				unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(Name.0 as *const _)) };
				let (t, d) = *self.last.lock().unwrap();
				(self.tracker.on_progress)(t, d, Some(S));
			}
		}
	}
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
	fn StartOperations(&self) -> windows_core::Result<()> { self.life.signal(); Ok(()) }
	fn FinishOperations(&self, _hr: HRESULT) -> windows_core::Result<()> { Ok(()) }
	fn PreRenameItem(&self, _f: u32, Item: Ref<IShellItem>, _n: &PCWSTR) -> windows_core::Result<()> { self.item(Item); self.check() }
	fn PostRenameItem(&self, _f: u32, I: Ref<IShellItem>, _n: &PCWSTR, Hr: HRESULT, _c: Ref<IShellItem>) -> windows_core::Result<()> {

		if Hr.is_err() {
			self.tracker.failures.lock().unwrap().push((Hr, fs_path(I)));
		}
		self.check()

	}
	fn PreMoveItem(&self, _f: u32, Item: Ref<IShellItem>, _d: Ref<IShellItem>, _n: &PCWSTR) -> windows_core::Result<()> { self.item(Item); self.check() }
	fn PostMoveItem(&self, _f: u32, I: Ref<IShellItem>, _d: Ref<IShellItem>, _n: &PCWSTR, Hr: HRESULT, c: Ref<IShellItem>) -> windows_core::Result<()> { self.record(Hr, I, c); self.check() }
	fn PreCopyItem(&self, _f: u32, Item: Ref<IShellItem>, _d: Ref<IShellItem>, _n: &PCWSTR) -> windows_core::Result<()> { self.item(Item); self.check() }
	fn PostCopyItem(&self, _f: u32, I: Ref<IShellItem>, _d: Ref<IShellItem>, _n: &PCWSTR, Hr: HRESULT, c: Ref<IShellItem>) -> windows_core::Result<()> { self.record(Hr, I, c); self.check() }
	fn PreDeleteItem(&self, F: u32, Item: Ref<IShellItem>) -> windows_core::Result<()> {

		let Sparing = self.tracker.spare_unrecyclable.load(Ordering::Relaxed);
		if Sparing && (F & 0x80u32 == 0 || !self.tracker.unrecyclable.lock().unwrap().is_empty()) {
			if F & 0x80u32 == 0
				&& let Some(P) = Item.as_ref().and_then(item_path)
			{
				self.tracker.unrecyclable.lock().unwrap().push(P);
			}
			return Err(windows::Win32::Foundation::ERROR_CANCELLED.to_hresult().into());
		}
		self.item(Item);
		self.check()

	}
	fn PostDeleteItem(&self, _f: u32, I: Ref<IShellItem>, Hr: HRESULT, c: Ref<IShellItem>) -> windows_core::Result<()> {

		if Hr.is_err() && self.tracker.spare_unrecyclable.load(Ordering::Relaxed) && !self.tracker.unrecyclable.lock().unwrap().is_empty() {
			return self.check();
		}
		self.record(Hr, I, c);
		self.check()

	}
	fn PreNewItem(&self, _f: u32, _d: Ref<IShellItem>, _n: &PCWSTR) -> windows_core::Result<()> { self.check() }
	fn PostNewItem(&self, _f: u32, _d: Ref<IShellItem>, _n: &PCWSTR, _t: &PCWSTR, _a: u32, _hr: HRESULT, _c: Ref<IShellItem>) -> windows_core::Result<()> { self.check() }
	fn UpdateProgress(&self, Total: u32, Done: u32) -> windows_core::Result<()> {

		*self.last.lock().unwrap() = (Total, Done);
		(self.tracker.on_progress)(Total, Done, None);
		self.check()

	}
	fn ResetTimer(&self) -> windows_core::Result<()> { Ok(()) }
	fn PauseTimer(&self) -> windows_core::Result<()> { Ok(()) }
	fn ResumeTimer(&self) -> windows_core::Result<()> { Ok(()) }
}

fn perform_tracked(Op: &IFileOperation, Tracker: Arc<Tracker>, Life: Arc<Life>) -> anyhow::Result<bool> {

	let Sink: IFileOperationProgressSink = Sink { tracker: Tracker.clone(), last: std::sync::Mutex::new((0, 0)), life: Life.clone() }.into();
	let Cookie = unsafe { Op.Advise(&Sink)? };
	let R = Life.while_working(&Tracker.cancel, || -> anyhow::Result<bool> {
		unsafe {
			Op.PerformOperations()?;
			Ok(!Op.GetAnyOperationsAborted()?.as_bool())
		}
	});
	unsafe {
		let _ = Op.Unadvise(Cookie);
	}
	if Tracker.cancel.load(Ordering::Relaxed) {
		return Ok(false);
	}
	R

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntoOwnFolder {
	pub folder: PathBuf,
}

impl std::fmt::Display for IntoOwnFolder {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(F, "The destination folder is a subfolder of the source folder ({}). Nothing was changed.", self.folder.display())
	}
}

impl std::error::Error for IntoOwnFolder {}

fn plain_key(P: &Path) -> String {

	let S = P.to_string_lossy().replace('/', "\\");
	let S = if let Some(Rest) = S.strip_prefix(r"\\?\UNC\") {
		format!(r"\\{Rest}")
	} else {
		S.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(S)
	};
	S.trim_end_matches('\\').to_lowercase()

}

pub fn name_inside(Inner: &Path, Outer: &Path) -> bool {

	let (I, O) = (plain_key(Inner), plain_key(Outer));
	I == O || I.strip_prefix(&O).is_some_and(|Rest| Rest.starts_with('\\'))

}

fn resolved(P: &Path) -> PathBuf {

	let mut Tail: Vec<std::ffi::OsString> = Vec::new();
	let mut Cur = P.to_path_buf();
	loop {
		if let Ok(Real) = std::fs::canonicalize(&Cur) {
			return Tail.iter().rev().fold(Real, |Acc, N| Acc.join(N));
		}
		match (Cur.file_name().map(|N| N.to_os_string()), Cur.parent().map(|d| d.to_path_buf())) {
			(Some(N), Some(d)) if !d.as_os_str().is_empty() => {
				Tail.push(N);
				Cur = d;
			}
			_ => return P.to_path_buf(),
		}
	}

}

pub fn lands_inside(DestDir: &Path, Src: &Path) -> bool {

	if name_inside(DestDir, Src) {
		return true;
	}
	match std::fs::symlink_metadata(Src) {
		Ok(M) if M.is_dir() && !crate::fastcopy::is_reparse(&M) => name_inside(&resolved(DestDir), &resolved(Src)),
		_ => false,
	}

}

pub fn refuse_into_own_folder(Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<()> {

	for S in Sources {
		let IsDir = std::fs::symlink_metadata(S).map(|M| M.is_dir()).unwrap_or(false);
		if IsDir && lands_inside(DestDir, S) {
			return Err(IntoOwnFolder { folder: S.clone() }.into());
		}
	}
	Ok(())

}

pub fn transfer_tracked(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {

	refuse_into_own_folder(Sources, DestDir)?;
	let SameDir = Sources.iter().all(|S| S.parent() == Some(DestDir));
	if Kind == Transfer::Move && SameDir {
		return Ok(true);
	}
	let mut Flags = FOF_ALLOWUNDO.0 as u32 | FOF_NOCONFIRMMKDIR.0 as u32 | FOFX_ADDUNDORECORD.0 | FOF_SILENT.0 as u32;
	if SameDir {
		Flags |= FOF_RENAMEONCOLLISION.0 as u32;
	}
	transfer_through_engine(Kind, Sources, DestDir, Flags, Tracker)

}

pub fn delete_tracked(Paths: &[PathBuf], Permanent: bool, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {

	let mut Flags = if Permanent { FOF_NOCONFIRMATION.0 as u32 } else { recycle_flags() };
	Flags |= FOF_SILENT.0 as u32;
	delete_through_engine(Paths, Permanent, Flags, Tracker)

}

#[cfg(test)]
pub(crate) mod probe {
	use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
	use windows::Win32::UI::WindowsAndMessaging::*;
	use windows::core::w;

	static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

	unsafe extern "system" fn ev(_: HWINEVENTHOOK, E: u32, H: HWND, Obj: i32, _: i32, _: u32, _: u32) {

		if Obj != 0 || H.0.is_null() {
			return;
		}
		let mut Buf = [0u16; 128];
		let N = unsafe { GetClassNameW(H, &mut Buf) };
		SEEN.lock().unwrap().push(format!("{E:#x} {}", String::from_utf16_lossy(&Buf[..N as usize])));

	}

	unsafe extern "system" fn owner_proc(H: HWND, M: u32, W: WPARAM, L: LPARAM) -> LRESULT {
		unsafe { DefWindowProcW(H, M, W, L) }
	}

	pub(crate) fn engine_windows_during<T: Send + 'static>(Job: impl FnOnce() -> T + Send + 'static) -> (T, Vec<String>) {

		SEEN.lock().unwrap().clear();
		unsafe {
			let Hinst = GetModuleHandleW(None).unwrap();
			let Class = w!("rf.test.engine.owner");
			RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(owner_proc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() });
			let Hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), Class, w!(""), WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, None, None, Some(Hinst.into()), None).unwrap();
			super::set_dialog_owner(Hwnd.0 as isize);
			let Pid = std::process::id();
			let H1 = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE, None, Some(ev), Pid, 0, WINEVENT_OUTOFCONTEXT);
			let H2 = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(ev), 0, 0, WINEVENT_OUTOFCONTEXT);
			let Worker = std::thread::spawn(Job);
			let mut Msg = MSG::default();
			while !Worker.is_finished() {
				while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
				std::thread::sleep(std::time::Duration::from_millis(1));
			}
			let R = Worker.join().unwrap();
			let _ = UnhookWinEvent(H1);
			let _ = UnhookWinEvent(H2);
			super::set_dialog_owner(0);
			let _ = DestroyWindow(Hwnd);
			let Seen = SEEN.lock().unwrap().clone();
			eprintln!("windows: {Seen:?}");
			(R, Seen)
		}

	}

	pub(crate) fn opened(Seen: &[String], Class: &str) -> bool {
		Seen.iter().any(|S| ["0x8000 ", "0x8002 ", "0x3 "].iter().any(|E| *S == format!("{E}{Class}")))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use windows_core::HRESULT;

	#[test]
	fn stop_ends_a_job_that_is_still_looking_up_its_items() {

		let Gone = std::env::temp_dir().join(format!("fw-stop-903-{}", std::process::id())).join("gone.jpg");
		let Stopped = || Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(std::sync::atomic::AtomicBool::new(true))));
		assert!(!delete_tracked(std::slice::from_ref(&Gone), true, Stopped()).unwrap());
		assert!(!transfer_tracked(Transfer::Copy, &[Gone], &std::env::temp_dir(), Stopped()).unwrap());

	}

	#[test]
	fn a_folder_inside_itself_is_known_by_name() {

		let P = Path::new;
		assert!(name_inside(P(r"C:\a"), P(r"C:\a")), "the same folder");
		assert!(name_inside(P(r"C:\a\b\c"), P(r"C:\a")), "a child");
		assert!(!name_inside(P(r"C:\ab"), P(r"C:\a")), "a sibling whose name starts the same");
		assert!(!name_inside(P(r"C:\a"), P(r"C:\a\b")), "the parent is not inside");
		assert!(name_inside(P(r"c:\A\b"), P(r"C:\a")), "another case");
		assert!(name_inside(P(r"C:\a\b"), P(r"C:\a\")), "a trailing separator on the source");
		assert!(name_inside(P(r"C:\a\b\"), P(r"C:\a")), "a trailing separator on the destination");
		assert!(name_inside(P("C:/a/b"), P(r"C:\a")), "forward slashes");
		assert!(name_inside(P(r"\\?\C:\a\b"), P(r"C:\a")), "a long-path prefix on the destination");
		assert!(name_inside(P(r"C:\a\b"), P(r"\\?\C:\a")), "a long-path prefix on the source");
		assert!(name_inside(P(r"\\?\UNC\nas\share\a\b"), P(r"\\NAS\share\a")), "a share in its long-path spelling");
		assert!(!name_inside(P(r"D:\a\b"), P(r"C:\a")), "another drive");

	}

	#[test]
	fn a_folder_into_itself_is_refused_before_anything_is_made() {

		let Base = std::env::temp_dir().join(format!("fw-intoself-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(Base.join("a").join("sub")).unwrap();
		std::fs::create_dir_all(Base.join("other")).unwrap();
		std::fs::write(Base.join("a").join("f.txt"), "x").unwrap();
		let a = Base.join("a");
		assert!(lands_inside(&a.join("sub").join("..").join("sub"), &a));
		assert!(lands_inside(&a.join("sub").join("new").join("deeper"), &a));
		assert!(!lands_inside(&Base.join("other"), &a));
		assert!(!lands_inside(&Base, &a), "the parent folder is where a copy of it is made beside it");
		let Link = Base.join("other").join("jump");
		let Made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&Link).arg(a.join("sub")).output().map(|O| O.status.success()).unwrap_or(false);
		if Made {
			assert!(lands_inside(&Link, &a), "through a junction");
			assert!(lands_inside(&Link.join("x"), &a), "below a junction");
		}
		let Failure = refuse_into_own_folder(&[a.clone()], &a.join("sub")).unwrap_err();
		assert!(Failure.downcast_ref::<IntoOwnFolder>().is_some());
		assert!(refuse_into_own_folder(&[a.join("f.txt")], &a).is_ok());
		assert!(refuse_into_own_folder(&[a.clone()], &Base.join("other")).is_ok());
		let t = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(std::sync::atomic::AtomicBool::new(false))));
		let R = transfer_tracked(Transfer::Copy, &[a.clone()], &a.join("sub"), t.clone());
		assert!(R.unwrap_err().downcast_ref::<IntoOwnFolder>().is_some());
		let R = crate::fastcopy::transfer(Transfer::Copy, &[a.clone()], &a.join("sub").join("new"), t);
		assert!(R.unwrap_err().downcast_ref::<IntoOwnFolder>().is_some());
		assert!(!a.join("sub").join("new").exists() && !a.join("sub").join("a").exists());
		if Made {
			let _ = std::process::Command::new("cmd").args(["/C", "rmdir"]).arg(&Link).output();
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn an_abort_over_missing_rights_is_tried_again_with_the_question() {

		let DeniedSrc = HRESULT(0x80270021_u32 as i32);
		assert!(!final_after_quiet(true, &[DeniedSrc]), "a file in Program Files: as measured in the quiet pass");
		assert!(!final_after_quiet(true, &[HRESULT(0x80070005_u32 as i32)]));
		assert!(!final_after_quiet(true, &[HRESULT(0x80070020_u32 as i32)]), "held by another program: the in-use question");
		assert!(!final_after_quiet(false, &[DeniedSrc]));
		assert!(final_after_quiet(true, &[COPYENGINE_E_USER_CANCELLED]), "issue 2832: No to the engine's question");
		assert!(final_after_quiet(true, &[COPYENGINE_E_USER_CANCELLED, DeniedSrc]), "a decline wins");
		assert!(final_after_quiet(false, &[ERROR_CANCELLED.to_hresult()]));
		assert!(final_after_quiet(true, &[HRESULT(0x80004005_u32 as i32)]), "aborted for a reason no second pass cures");
		assert!(!final_after_quiet(false, &[HRESULT(0x80004005_u32 as i32)]));

	}

	#[test]
	fn a_move_the_engine_gave_up_on_is_an_error_and_a_decline_is_not() {

		use windows::Win32::Foundation::E_FAIL;
		let EndsWith = |Hr: HRESULT| {
			let t = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
			quietly(vec![r"C:\music\a.mp3".into()], Held::Move, 0, t, |Items, _, t| {
				t.failures.lock().unwrap().push((Hr, Some(Items[0].clone())));
				Ok(false)
			})
		};
		let E = EndsWith(E_FAIL).unwrap_err();
		assert_eq!(E.downcast_ref::<windows::core::Error>().map(|E| E.code()), Some(E_FAIL));
		assert!(format!("{E:#}").contains("a.mp3"), "{E:#}");
		assert!(!EndsWith(COPYENGINE_E_USER_CANCELLED).unwrap(), "the user said No");

	}

	#[test]
	fn a_short_hold_is_waited_out_before_the_in_use_window() {

		let File = std::env::temp_dir().join(format!("fw-held-{}", std::process::id()));
		std::fs::write(&File, b"x").unwrap();
		let RunWith = |HeldFor: u32| {
			let Asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
			let mut t = Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
			let a = Asked.clone();
			t.in_use = Some(Box::new(move |_, _| {
				a.fetch_add(1, Ordering::Relaxed);
				false
			}));
			let Passes = std::sync::atomic::AtomicU32::new(0);
			let R = quietly(vec![File.clone()], Held::Delete, 0, Arc::new(t), |Items, _, t| {
				if Passes.fetch_add(1, Ordering::Relaxed) < HeldFor {
					t.failures.lock().unwrap().push((HRESULT(0x80070020_u32 as i32), Some(Items[0].clone())));
				}
				Ok(true)
			});
			(R.is_ok(), Asked.load(Ordering::Relaxed))
		};
		assert_eq!(RunWith(1), (true, 0));
		assert_eq!(RunWith(u32::MAX), (false, 1));
		std::fs::remove_file(&File).unwrap();

	}

	#[test]
	fn a_decline_is_known_from_other_failures() {

		assert!(declined(ERROR_CANCELLED.to_hresult()));
		assert!(declined(COPYENGINE_E_USER_CANCELLED));
		assert!(!declined(HRESULT(0x80070020_u32 as i32)));
		assert!(!declined(HRESULT(0x80070005_u32 as i32)));

	}

	#[test]
	fn a_recycle_delete_asks_no_second_question() {

		assert_ne!(recycle_flags() & FOF_NOCONFIRMATION.0 as u32, 0);
		assert_ne!(recycle_flags() & FOF_ALLOWUNDO.0 as u32, 0);

	}

	#[test]
	fn unique() {

		if guard::not_run_without_shell("fileops::tests::unique") {
			return;
		}
		let d = std::env::temp_dir().join(format!("fw-uniq-{}", std::process::id()));
		std::fs::create_dir_all(&d).unwrap();
		let a = new_folder(&d, "Yeni klasör").unwrap();
		let B = new_folder(&d, "Yeni klasör").unwrap();
		assert!(a.ends_with("Yeni klasör"));
		assert!(B.ends_with("Yeni klasör (2)"));
		let F = new_text_file(&d, "Yeni Metin Belgesi").unwrap();
		assert!(rename(&F, "x.txt").unwrap());
		assert!(d.join("x.txt").exists());
		assert!(transfer(Transfer::Copy, &[d.join("x.txt")], &d).unwrap());
		let N = std::fs::read_dir(&d).unwrap().count();
		assert_eq!(N, 4);
		let Calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
		let C2 = Calls.clone();
		let t = Arc::new(Tracker::new(
			Box::new(move |_, _, _| {
				C2.fetch_add(1, Ordering::Relaxed);
			}),
			Arc::new(AtomicBool::new(false)),
		));
		std::fs::create_dir_all(d.join("dst")).unwrap();
		assert!(transfer_tracked(Transfer::Copy, &[d.join("x.txt")], &d.join("dst"), t.clone()).unwrap());
		assert!(d.join("dst").join("x.txt").exists());
		assert!(Calls.load(Ordering::Relaxed) > 0);
		let Res = t.results.lock().unwrap().clone();
		assert_eq!(Res.len(), 1);
		assert!(Res[0].1.ends_with("dst\\x.txt"), "{Res:?}");
		std::fs::remove_dir_all(&d).unwrap();

	}

	fn scratch(Name: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-noshell-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		d

	}

	#[test]
	fn the_shell_engine_gives_an_item_the_name_asked_for() {

		let d = scratch("names");
		std::fs::create_dir_all(d.join("dst")).unwrap();
		std::fs::write(d.join("photo (2).jpg"), b"mine").unwrap();
		std::fs::write(d.join("other.jpg"), b"other").unwrap();
		for Kind in [Transfer::Copy, Transfer::Move] {
			let t = quiet_tracker();
			t.names.lock().unwrap().insert(d.join("photo (2).jpg"), "photo.jpg".into());
			assert!(transfer_tracked(Kind, &[d.join("photo (2).jpg"), d.join("other.jpg")], &d.join("dst"), t.clone()).unwrap());
			assert_eq!(std::fs::read(d.join("dst").join("photo.jpg")).unwrap(), b"mine", "{Kind:?}");
			assert!(d.join("dst").join("other.jpg").exists() && !d.join("dst").join("photo (2).jpg").exists(), "{Kind:?}");
			assert!(t.results.lock().unwrap().iter().any(|(_, made)| made.ends_with("photo.jpg")), "{Kind:?}");
			assert_eq!(d.join("photo (2).jpg").exists(), Kind == Transfer::Copy);
			std::fs::remove_dir_all(d.join("dst")).unwrap();
			std::fs::create_dir_all(d.join("dst")).unwrap();
		}
		std::fs::remove_dir_all(&d).unwrap();

	}

	#[test]
	fn a_file_named_like_a_device_is_deleted_for_good() {

		let d = scratch("device-name");
		let Nul = d.join("nul");
		let Verbatim = PathBuf::from(format!(r"\\?\{}", Nul.display()));
		std::fs::write(&Verbatim, b"x").unwrap();
		std::fs::write(d.join("nulx.txt"), b"x").unwrap();
		assert!(device_named(&Nul));
		assert!(!device_named(&d.join("nulx.txt")) && !device_named(&d) && !device_named(&Verbatim));
		assert!(!device_named(Path::new(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\nul")));
		assert!(std::fs::remove_file(&Nul).is_err() && Verbatim.exists(), "a plain delete does not reach it");
		assert!(delete_tracked(std::slice::from_ref(&Nul), true, quiet_tracker()).unwrap());
		assert!(!Verbatim.exists());
		assert!(d.join("nulx.txt").exists());
		let _ = std::fs::remove_dir_all(&d);

	}

	#[test]
	fn a_paused_copy_of_the_shells_engine_waits_until_it_is_resumed() {

		if guard::not_run_without_shell("fileops::tests::a_paused_copy_of_the_shells_engine_waits_until_it_is_resumed") {
			return;
		}
		let d = scratch("pause");
		std::fs::write(d.join("a.txt"), b"x").unwrap();
		std::fs::create_dir_all(d.join("dst")).unwrap();
		let t = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
		t.paused.store(true, Ordering::Relaxed);
		let (T2, D2) = (t.clone(), d.clone());
		let Work = std::thread::spawn(move || transfer_tracked(Transfer::Copy, &[D2.join("a.txt")], &D2.join("dst"), T2));
		std::thread::sleep(std::time::Duration::from_millis(1500));
		assert!(!d.join("dst").join("a.txt").exists(), "nothing is copied while paused");
		assert!(!Work.is_finished(), "the copy waits");
		t.paused.store(false, Ordering::Relaxed);
		assert!(Work.join().unwrap().unwrap());
		assert!(d.join("dst").join("a.txt").exists());
		let _ = std::fs::remove_dir_all(&d);

	}

	#[test]
	#[ignore]
	fn a_pause_holds_the_shells_engine_in_the_middle_of_one_big_file() {

		use std::io::Write;
		use std::time::{Duration, Instant};
		let d = scratch("pause-big");
		let Big = d.join("big.bin");
		{
			let mut F = std::fs::File::create(&Big).unwrap();
			let Block = vec![0x5Au8; 8 << 20];
			for _ in 0..384 {
				F.write_all(&Block).unwrap();
			}
		}
		let Plain = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
		let T0 = Instant::now();
		assert!(transfer_tracked(Transfer::Copy, std::slice::from_ref(&Big), &d, Plain).unwrap());
		let Whole = T0.elapsed();
		let Started = Arc::new(AtomicBool::new(false));
		let Last = Arc::new(std::sync::Mutex::new((0u32, 0u32)));
		let (S2, L2) = (Started.clone(), Last.clone());
		let t = Arc::new(Tracker::new(
			Box::new(move |Total, Done, _| {
				*L2.lock().unwrap() = (Total, Done);
				if Done > 0 && Done < Total {
					S2.store(true, Ordering::Relaxed);
				}
			}),
			Arc::new(AtomicBool::new(false)),
		));
		let (T2, D2, B2) = (t.clone(), d.clone(), Big.clone());
		let Work = std::thread::spawn(move || transfer_tracked(Transfer::Copy, std::slice::from_ref(&B2), &D2, T2));
		while !Started.load(Ordering::Relaxed) {
			assert!(!Work.is_finished(), "the copy ended before it reported any progress");
			std::thread::sleep(Duration::from_millis(2));
		}
		t.paused.store(true, Ordering::Relaxed);
		std::thread::sleep(Duration::from_millis(500));
		let AtPause = *Last.lock().unwrap();
		std::thread::sleep(Duration::from_secs(6));
		let After = *Last.lock().unwrap();
		let Held = !Work.is_finished();
		let R0 = Instant::now();
		t.paused.store(false, Ordering::Relaxed);
		assert!(Work.join().unwrap().unwrap());
		let Rest = R0.elapsed();
		println!("whole {Whole:?}, paused at {AtPause:?}, after 6 s {After:?}, held {Held}, rest after resume {Rest:?}");
		let _ = std::fs::remove_dir_all(&d);
		assert!(Held, "the copy finished while it was paused");
		assert_eq!(AtPause, After, "progress moved while paused");
		let Part = AtPause.1 as f64 / AtPause.0.max(1) as f64;
		assert!(Rest.as_secs_f64() > Whole.as_secs_f64() * (1.0 - Part) * 0.3, "the rest took {Rest:?} of a {Whole:?} copy paused at {Part:.2}");

	}

	#[test]
	fn without_a_shell_a_rename_is_a_plain_rename_that_does_not_replace() {

		let d = scratch("rename");
		std::fs::write(d.join("a.txt"), b"a").unwrap();
		std::fs::write(d.join("b.txt"), b"b").unwrap();
		guard::with_no_shell(|| {
			assert!(rename(&d.join("a.txt"), "c.txt").unwrap());
			assert!(!d.join("a.txt").exists() && d.join("c.txt").exists());
			assert!(rename(&d.join("c.txt"), "b.txt").is_err());
			assert_eq!(std::fs::read(d.join("b.txt")).unwrap(), b"b");
			assert!(d.join("c.txt").exists());
		});
		let _ = std::fs::remove_dir_all(&d);

	}

	#[test]
	fn without_a_shell_the_recycle_bin_and_the_shells_copy_are_refused_and_nothing_is_touched() {

		let d = scratch("refuse");
		let F = d.join("keep.txt");
		std::fs::write(&F, b"x").unwrap();
		std::fs::create_dir_all(d.join("dst")).unwrap();
		guard::with_no_shell(|| {
			let t = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
			let E = delete_tracked(std::slice::from_ref(&F), false, t.clone()).expect_err("the bin needs the shell");
			assert_eq!(E.downcast_ref::<NoShellEngine>().map(|n| n.op), Some(Op::RecycleDelete), "{E:#}");
			let E = delete(std::slice::from_ref(&F), false).expect_err("same, untracked");
			assert!(E.downcast_ref::<NoShellEngine>().is_some());
			let E = transfer_tracked(Transfer::Copy, std::slice::from_ref(&F), &d.join("dst"), t.clone()).expect_err("the engine copy needs the shell");
			assert_eq!(E.downcast_ref::<NoShellEngine>().map(|n| n.op), Some(Op::Copy));
			let E = transfer(Transfer::Move, std::slice::from_ref(&F), &d.join("dst")).expect_err("and so does a move");
			assert_eq!(E.downcast_ref::<NoShellEngine>().map(|n| n.op), Some(Op::Move));
			let E = shell_copy(std::slice::from_ref(&F), &d.join("dst"), 0).expect_err("and the plain shell copy");
			assert!(E.downcast_ref::<NoShellEngine>().is_some());
		});
		assert!(F.exists(), "a refused operation leaves the file where it is");
		assert!(std::fs::read_dir(d.join("dst")).unwrap().next().is_none());
		let _ = std::fs::remove_dir_all(&d);

	}

	#[test]
	fn without_a_shell_a_permanent_delete_is_our_own_and_a_missing_item_is_done() {

		let d = scratch("permanent");
		std::fs::create_dir_all(d.join("tree/sub")).unwrap();
		std::fs::write(d.join("tree/sub/f.txt"), b"1").unwrap();
		std::fs::write(d.join("lone.txt"), b"2").unwrap();
		let t = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
		guard::with_no_shell(|| {
			let Gone = d.join("never-existed.txt");
			assert!(delete_tracked(&[d.join("tree"), d.join("lone.txt"), Gone], true, t.clone()).unwrap());
		});
		assert!(!d.join("tree").exists() && !d.join("lone.txt").exists());
		let _ = std::fs::remove_dir_all(&d);

	}

	#[test]
	#[ignore]
	fn denied_delete_quiet_look() {

		let Dir = std::env::temp_dir().join(format!("fw-3622-look-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("kept.txt");
		std::fs::write(&File, "x").unwrap();
		let Me = std::env::var("USERNAME").unwrap();
		let Icacls = |Args: &[&str]| std::process::Command::new("icacls").args(Args).output().map(|O| O.status.success()).unwrap_or(false);
		assert!(Icacls(&[File.to_str().unwrap(), "/deny", &format!("{Me}:(DE)")]));
		assert!(Icacls(&[Dir.to_str().unwrap(), "/deny", &format!("{Me}:(DC)")]));
		for (Name, Flags) in [("permanent", FOF_NOCONFIRMATION.0 as u32), ("recycle", recycle_flags())] {
			let Tracker = quiet_tracker();
			let (t, F) = (Tracker.clone(), File.clone());
			let R = engine(Op::PermanentDelete, move |Life| {
				let Op = new_op(Flags | FOF_NOERRORUI.0 as u32)?;
				unsafe { Op.DeleteItem(&item(&F)?, None)? };
				perform_tracked(&Op, t, Life)
			});
			let Failures: Vec<String> = Tracker.failures.lock().unwrap().iter().map(|(H, _)| format!("{:#010x}", H.0 as u32)).collect();
			println!("{Name}: result {R:?}, failures {Failures:?}, declined {:?}, still there {}", Tracker.failures.lock().unwrap().iter().map(|(H, _)| declined(*H)).collect::<Vec<_>>(), File.exists());
		}
		let _ = Icacls(&[Dir.to_str().unwrap(), "/remove:d", &Me]);
		let _ = Icacls(&[File.to_str().unwrap(), "/remove:d", &Me]);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn what_the_bin_does_not_take_is_set_aside_and_the_rest_is_recycled() {

		use std::cell::RefCell;
		use std::collections::HashSet;
		let P = |S: &str| PathBuf::from(S);
		let Asked: Vec<PathBuf> = [r"C:\a\1.txt", r"C:\a\2.txt", r"C:\a\huge.img", r"\\nas\share\x.txt", r"C:\a\3.txt", r"C:\a\4.txt", r"C:\a\5.txt"].iter().map(|S| P(S)).collect();
		let OnDisk: RefCell<HashSet<PathBuf>> = RefCell::new(Asked.iter().cloned().collect());
		let NoBin = |Q: &Path| Q.to_string_lossy().starts_with(r"\\");
		let TooBig = |Q: &Path| Q.to_string_lossy().ends_with("huge.img");
		let Passes = RefCell::new(0);
		let mut Spared = Vec::new();
		let Done = recycle_what_fits(
			&Asked,
			&mut |Items: &[PathBuf]| {
				*Passes.borrow_mut() += 1;
				if Items.iter().any(|Q| NoBin(Q) || TooBig(Q)) {
					return Ok(Pass::Refused);
				}
				for Q in Items {
					OnDisk.borrow_mut().remove(Q);
				}
				Ok(Pass::Done(true))
			},
			&NoBin,
			&|Q: &Path| OnDisk.borrow().contains(Q),
			&mut Spared,
		);
		assert!(matches!(Done, Ok(true)));
		Spared.sort();
		assert_eq!(Spared, [P(r"\\nas\share\x.txt"), P(r"C:\a\huge.img")]);
		let mut Left: Vec<PathBuf> = OnDisk.borrow().iter().cloned().collect();
		Left.sort();
		assert_eq!(Left, Spared);
		assert!(*Passes.borrow() <= 8, "{} passes for seven items", Passes.borrow());

		let mut none = Vec::new();
		let mut N = 0;
		let IsOk = recycle_what_fits(&Asked[..2], &mut |_: &[PathBuf]| { N += 1; Ok(Pass::Done(true)) }, &NoBin, &|_: &Path| true, &mut none);
		assert!(matches!(IsOk, Ok(true)) && none.is_empty() && N == 1);

		let mut cancelled = Vec::new();
		let mut Tries = Vec::new();
		let IsOk = recycle_what_fits(
			&Asked[..3],
			&mut |Items: &[PathBuf]| {
				Tries.push(Items.len());
				Ok(if Items.len() == 3 { Pass::Refused } else { Pass::Done(false) })
			},
			&NoBin,
			&|_: &Path| true,
			&mut cancelled,
		);
		assert!(matches!(IsOk, Ok(false)));
		assert_eq!(Tries, [3, 1], "the second half must not run after a cancelled first");

		let mut SpareAll = Vec::new();
		let mut Ran = 0;
		let IsOk = recycle_what_fits(&[], &mut |_: &[PathBuf]| { Ran += 1; Ok(Pass::Done(true)) }, &NoBin, &|_: &Path| true, &mut SpareAll);
		assert!(matches!(IsOk, Ok(true)) && Ran == 0, "an empty pass must not run");

	}

	#[test]
	#[ignore]
	fn nuke_warning_look() {

		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
		let Local = std::env::temp_dir().join(format!("fw-3806-look-{}", std::process::id()));
		std::fs::create_dir_all(&Local).unwrap();
		let AsUnc = |P: &Path| {
			let S = P.to_string_lossy();
			PathBuf::from(format!(r"\\localhost\{}$\{}", &S[..1], &S[3..]))
		};
		let Files: Vec<PathBuf> = ["first.txt", "no-bin.txt", "last.txt"].iter().map(|N| Local.join(N)).collect();
		for F in &Files {
			std::fs::write(F, "x").unwrap();
		}
		let Asked = Arc::new(AtomicBool::new(false));
		let (Stop, Saw) = (Arc::new(AtomicBool::new(false)), Asked.clone());
		let Stopper = Stop.clone();
		let Watcher = std::thread::spawn(move || {
			let Me = std::process::id();
			while !Stopper.load(Ordering::Relaxed) {
				std::thread::sleep(std::time::Duration::from_millis(150));
				unsafe extern "system" fn each(H: HWND, L: LPARAM) -> windows::core::BOOL {

					let V = unsafe { &mut *(L.0 as *mut (u32, Vec<isize>)) };
					let mut Pid = 0;
					unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
					if Pid == V.0 && unsafe { IsWindowVisible(H) }.as_bool() {
						V.1.push(H.0 as isize);
					}
					true.into()

				}
				let mut St: (u32, Vec<isize>) = (Me, Vec::new());
				unsafe {
					let _ = EnumWindows(Some(each), LPARAM(&mut St as *mut _ as isize));
				}
				for H in St.1 {
					let Hw = HWND(H as *mut _);
					let (mut c, mut t) = ([0u16; 64], [0u16; 128]);
					let N = unsafe { GetClassNameW(Hw, &mut c) } as usize;
					let M = unsafe { GetWindowTextW(Hw, &mut t) } as usize;
					println!("  window class={} title={:?}", String::from_utf16_lossy(&c[..N]), String::from_utf16_lossy(&t[..M]));
					Saw.store(true, Ordering::Relaxed);
					let _ = unsafe { PostMessageW(Some(Hw), WM_CLOSE, WPARAM(0), LPARAM(0)) };
				}
			}
		});
		let Tracker = if std::env::var("FW_3806_APP").is_ok() {
			let mut t = Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
			t.in_use = Some(Box::new(|_, _| false));
			Arc::new(t)
		} else {
			quiet_tracker()
		};
		let Big = std::env::var("FW_3806_BIG").ok().and_then(|G| G.parse::<u64>().ok());
		if let Some(Gb) = Big {
			let IsOk = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&Files[1]).status().is_ok_and(|S| S.success());
			assert!(IsOk, "fsutil could not make the file sparse");
			std::fs::OpenOptions::new().write(true).open(&Files[1]).unwrap().set_len(Gb << 30).unwrap();
			println!("  no-bin.txt is now a sparse file of {Gb} GB");
		}
		let Middle = if Big.is_some() { Files[1].clone() } else { AsUnc(&Files[1]) };
		let AskedFor = vec![Files[0].clone(), Middle, Files[2].clone()];
		let R = delete_tracked(&AskedFor, false, Tracker.clone());
		Stop.store(true, Ordering::Relaxed);
		Watcher.join().unwrap();
		let InBin = Tracker.results.lock().unwrap().clone();
		let Failures: Vec<String> = Tracker.failures.lock().unwrap().iter().map(|(H, _)| format!("{:#010x}", H.0 as u32)).collect();
		println!("result {R:?}, Windows asked: {}, failures {Failures:?}", Asked.load(Ordering::Relaxed));
		for F in &Files {
			println!("  {}: still there {}", F.file_name().unwrap().to_string_lossy(), F.exists());
		}
		println!("  recycled: {}", InBin.len());
		for (_, Bin) in &InBin {
			let _ = std::fs::remove_file(Bin);
			if let Some(Name) = Bin.file_name().and_then(|N| N.to_str()) {
				let _ = std::fs::remove_file(Bin.with_file_name(Name.replacen("$R", "$I", 1)));
			}
		}
		let _ = std::fs::remove_dir_all(&Local);

	}

	#[test]
	#[ignore]
	fn protected_copy_look() {

		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{
			EnumWindows, GW_OWNER, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
			PostMessageW, WM_CLOSE,
		};
		let Src = std::env::temp_dir().join("fw-187-look.txt");
		std::fs::write(&Src, "x").unwrap();
		let Dest = PathBuf::from(r"C:\Program Files (x86)");
		let Watcher = std::thread::spawn(|| {
			let Me = std::process::id();
			let mut Seen = std::collections::HashSet::new();
			for _ in 0..40 {
				std::thread::sleep(std::time::Duration::from_millis(150));
				let mut Found: Vec<isize> = Vec::new();
				unsafe extern "system" fn each(H: HWND, L: LPARAM) -> windows::core::BOOL {

					let V = unsafe { &mut *(L.0 as *mut (u32, Vec<isize>)) };
					let mut Pid = 0;
					unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
					if Pid == V.0 && unsafe { IsWindowVisible(H) }.as_bool() {
						V.1.push(H.0 as isize);
					}
					true.into()

				}
				let mut St: (u32, Vec<isize>) = (Me, Vec::new());
				unsafe {
					let _ = EnumWindows(Some(each), LPARAM(&mut St as *mut _ as isize));
				}
				Found.extend(St.1);
				for H in Found {
					let Hw = HWND(H as *mut _);
					if Seen.insert(H) {
						let mut c = [0u16; 64];
						let mut t = [0u16; 128];
						let N = unsafe { GetClassNameW(Hw, &mut c) } as usize;
						let M = unsafe { GetWindowTextW(Hw, &mut t) } as usize;
						let Owner = unsafe { GetWindow(Hw, GW_OWNER) }.map(|O| O.0 as isize).unwrap_or(0);
						let Front = unsafe { GetForegroundWindow() }.0 as isize == H;
						println!("window {H:#x} class={} title={:?} owner={Owner:#x} in_front={Front}", String::from_utf16_lossy(&c[..N]), String::from_utf16_lossy(&t[..M]));
					}
					std::thread::sleep(std::time::Duration::from_millis(400));
					let _ = unsafe { PostMessageW(Some(Hw), WM_CLOSE, WPARAM(0), LPARAM(0)) };
				}
			}
		});
		if std::env::var("FW_187_OWNER").is_ok() {
			use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW};
			let (Tx, Rx) = std::sync::mpsc::channel::<isize>();
			std::thread::spawn(move || {
				use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG};
				let Owner = unsafe {
					CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), windows::core::w!("fw-187 owner"), WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, None, None, None, None)
				}
				.unwrap();
				let _ = Tx.send(Owner.0 as isize);
				let mut Msg = MSG::default();
				while unsafe { GetMessageW(&mut Msg, None, 0, 0) }.as_bool() {
					unsafe { DispatchMessageW(&Msg) };
				}
			});
			let Owner = Rx.recv().unwrap();
			println!("owner window {Owner:#x}");
			set_dialog_owner(Owner);
		}
		if std::env::var("FW_195_NEW_FOLDER").is_ok() {
			let R = new_folder(&Dest, "fw-195-look");
			println!("new folder: {R:?}; made: {}", Dest.join("fw-195-look").exists());
		} else {
			let t = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
			let R = transfer_tracked(Transfer::Copy, &[Src.clone()], &Dest, t);
			println!("result: {R:?}; written: {}", Dest.join("fw-187-look.txt").exists());
		}
		Watcher.join().unwrap();
		let _ = std::fs::remove_file(&Src);

	}

	#[test]
	#[ignore = "uses the real shell engine"]
	fn rename_opens_no_progress_window() {

		let d = std::env::temp_dir().join(format!("fw-1123-{}", std::process::id()));
		std::fs::create_dir_all(d.join("aaa")).unwrap();
		let P = d.join("aaa");
		let (R, Seen) = super::probe::engine_windows_during(move || rename(&P, "aaa2").map_err(|E| E.to_string()));
		let Renamed = d.join("aaa2").exists();
		let _ = std::fs::remove_dir_all(&d);
		assert_eq!(R, Ok(true));
		assert!(Renamed);
		assert!(!super::probe::opened(&Seen, "OperationStatusWindow"), "the engine showed its progress window: {Seen:?}");

	}
}
