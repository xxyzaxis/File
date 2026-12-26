use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, AppContext, SharedString};
use parking_lot::Mutex;

use crate::t;

pub const OFFERED: bool = true;

pub static ON: AtomicBool = AtomicBool::new(false);

pub static WOULD_HELP: AtomicBool = AtomicBool::new(false);

static NOTE: Mutex<Option<SharedString>> = Mutex::new(None);

static BUSY: AtomicBool = AtomicBool::new(false);

pub static OUTDATED: AtomicBool = AtomicBool::new(false);

pub fn check_version() {

	refresh_state();
	if !ON.load(Ordering::Relaxed) {
		OUTDATED.store(false, Ordering::Relaxed);
		return;
	}
	match fw_elevate::win::call(&fw_elevate::Request::Version).map(|A| fw_elevate::parse_version_answer(&A)) {
		Ok(Some((V, _))) if V < fw_elevate::HELPER_VERSION => {
			log::warn!("admin helper: version {V} is set up, this build needs {}; the window asks to update it", fw_elevate::HELPER_VERSION);
			OUTDATED.store(true, Ordering::Relaxed);
		}
		Ok(None) => OUTDATED.store(true, Ordering::Relaxed),
		Ok(Some(_)) => OUTDATED.store(false, Ordering::Relaxed),
		Err(E) => log::info!("admin helper: no answer to the version question ({E:?})"),
	}

}

pub fn refresh_state() {

	let On = fw_elevate::win::user_sid().is_some_and(|Sid| fw_elevate::win::task_exists(&Sid));
	ON.store(On, Ordering::Relaxed);

}

pub fn note() -> Option<SharedString> {
	NOTE.lock().clone()
}

pub fn busy() -> bool {
	BUSY.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
	Ready,
	Limited,
	Declined,
	Missing,
	Failed,
	Unreached,
	Removed,
}

fn words(O: Outcome) -> SharedString {
	match O {
		Outcome::Ready => t!("Hazır: yardımcı yönetici izniyle çalışıyor."),
		Outcome::Limited => t!("Bu hesap yönetici değil: yardımcı kuruldu ama yönetici izni olmadan çalışıyor."),
		Outcome::Declined => t!("Windows izin vermedi; hiçbir şey değişmedi."),
		Outcome::Missing => t!("Yardımcı program uygulamanın yanında bulunamadı."),
		Outcome::Failed => t!("Yardımcı kurulamadı ya da kaldırılamadı."),
		Outcome::Unreached => t!("Yardımcı kuruldu ama ona ulaşılamadı."),
		Outcome::Removed => t!("Kapatıldı; yardımcı ve görevi kaldırıldı."),
	}
	.into()
}

fn turn(On: bool) -> Outcome {

	let Some(Sid) = fw_elevate::win::user_sid() else { return Outcome::Failed };
	let Some(Helper) = std::env::current_exe().ok().and_then(|E| E.parent().map(|D| D.join(fw_elevate::EXE_NAME))).filter(|P| P.is_file())
	else {
		return Outcome::Missing;
	};
	let Args = format!("{} --user {Sid}", if On { "install" } else { "uninstall" });
	match fw_elevate::win::run_elevated(&Helper, &Args) {
		fw_elevate::win::PromptResult::Declined => return Outcome::Declined,
		fw_elevate::win::PromptResult::NotStarted => return Outcome::Missing,
		fw_elevate::win::PromptResult::Ran(Code) if Code != fw_elevate::exit::OK => {
			log::warn!("admin helper: {} ended with {Code}", if On { "install" } else { "uninstall" });
			return Outcome::Failed;
		}
		fw_elevate::win::PromptResult::Ran(_) => {}
	}
	if !On {
		return Outcome::Removed;
	}
	match fw_elevate::win::call(&fw_elevate::Request::Version).map(|A| fw_elevate::parse_version_answer(&A)) {
		Ok(Some((_, true))) => Outcome::Ready,
		Ok(Some((_, false))) => Outcome::Limited,
		Ok(None) | Err(_) => {
			log::warn!("admin helper: set up, but no answer");
			Outcome::Unreached
		}
	}

}

pub fn fast_tree(Root: &std::path::Path, Cancel: &AtomicBool, Progress: &fw_win::diskusage::Progress) -> Option<fw_win::diskusage::DiskTree> {

	use fw_win::mft::{Name, Record, Table};
	if !ON.load(Ordering::Relaxed) {
		if fw_win::diskusage::mft_volume(Root).is_some() {
			WOULD_HELP.store(true, Ordering::Relaxed);
		}
		return None;
	}
	let Letter = fw_win::diskusage::mft_volume(Root)?;
	let Started = std::time::Instant::now();
	let mut table = Table::default();
	let Answer = fw_elevate::win::call_mft(
		Letter,
		Cancel,
		|L| {
			if L.record > 100_000_000u32 {
				return;
			}
			table.add(Record {
				number: L.record as u64,
				dir: L.dir,
				names: vec![Name { parent: L.parent as u64, name: L.name.to_string() }],
				size: L.size,
				alloc: L.alloc,
				has_size: !L.dir,
				attrs: if L.dir { 0x10 } else { 0x20 },
				..Default::default()
			});
		},
		|N| Progress.entries.store(N, Ordering::Relaxed),
	);
	if let Err(E) = Answer {
		log::info!("disk usage: the file table of {Letter}: was not used ({E:?}), walking");
		return None;
	}
	let Read = Started.elapsed();
	Progress.entries.store(0, Ordering::Relaxed);
	let Tree = fw_win::diskusage::DiskTree::from_mft(Root, &table, Cancel, Progress);
	log::info!("disk usage: {Letter}: from the file table, {} entries, helper {Read:?}, tree {:?}", table.links.len(), Started.elapsed());
	Tree

}

pub fn save_shortcut(Path: &std::path::Path, D: &fw_win::shortcut::Details) -> Result<(), String> {

	if !ON.load(Ordering::Relaxed) {
		return Err(t!("Bu kısayolu değiştirmek yönetici izni ister").to_string());
	}
	let Req = fw_elevate::Request::Shortcut(fw_elevate::ShortcutSave {
		path: Path.to_string_lossy().into_owned(),
		details: fw_elevate::ShortcutDetails {
			target: D.target.clone(),
			args: D.args.clone(),
			working_dir: D.working_dir.clone(),
			comment: D.comment.clone(),
			show: D.show,
			hotkey: D.hotkey,
			icon: D.icon.clone(),
			icon_index: D.icon_index,
			run_as_admin: D.run_as_admin,
		},
	});
	match fw_elevate::win::call(&Req) {
		Ok(Ans) if Ans == "ok" => {
			if let Some(Dir) = Path.parent() {
				fw_win::shell::notify_updated(Dir);
			}
			Ok(())
		}
		Ok(Ans) if Ans.starts_with("err ") => {
			log::warn!("admin helper: shortcut save failed: {Ans}");
			Err(t!("Bu kısayolu değiştirmek yönetici izni ister").to_string())
		}
		Ok(Other) => {
			log::warn!("admin helper: shortcut save unexpected answer: {Other}");
			Err(t!("Bu kısayolu değiştirmek yönetici izni ister").to_string())
		}
		Err(E) => {
			log::warn!("admin helper: shortcut save call failed: {E:?}");
			Err(t!("Bu kısayolu değiştirmek yönetici izni ister").to_string())
		}
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedDelete {
	Done,
	Declined,
	Failed,
	Unavailable,
}

pub fn delete_shared(Paths: &[std::path::PathBuf]) -> SharedDelete {

	if !ON.load(Ordering::Relaxed) {
		return SharedDelete::Unavailable;
	}
	let Req = fw_elevate::Request::DeleteShared(Paths.iter().map(|P| P.to_string_lossy().into_owned()).collect());
	match fw_elevate::win::call(&Req) {
		Ok(Ans) if Ans == "ok" => SharedDelete::Done,
		Ok(Ans) if Ans == "declined" => SharedDelete::Declined,
		Ok(Ans) if Ans == "refused" => SharedDelete::Unavailable,
		Ok(Ans) => {
			log::warn!("admin helper: shared delete answered {Ans}");
			SharedDelete::Failed
		}
		Err(E) => {
			log::info!("admin helper: no answer to a shared delete ({E:?})");
			SharedDelete::Unavailable
		}
	}

}

pub(crate) fn eject_fake() -> bool {
	std::env::var_os("FOLDWICK_EJECT_FAKE").is_some()
}

pub fn usb_stop(Letter: char) -> Result<String, String> {

	if eject_fake() {
		std::thread::sleep(std::time::Duration::from_millis(200));
		return Ok("USB\\VID_FAKE\\RF3020".to_string());
	}
	if !ON.load(Ordering::Relaxed) {
		return Err(t!("Zorla durdurmak için yönetici yardımcısı gerekli: Ayarlar → Gelişmiş").to_string());
	}
	let Req = fw_elevate::Request::UsbStop(Letter.to_ascii_uppercase());
	match fw_elevate::win::call(&Req) {
		Ok(Ans) => match Ans.strip_prefix("ok ") {
			Some(Id) if !Id.is_empty() => Ok(Id.to_string()),
			_ if Ans == "declined" => Err(String::new()),
			_ => {
				log::warn!("admin helper: usb stop failed: {Ans}");
				Err(t!("Aygıt zorla durdurulamadı").to_string())
			}
		},
		Err(E) => {
			log::warn!("admin helper: usb stop call failed: {E:?}");
			Err(t!("Aygıt zorla durdurulamadı").to_string())
		}
	}

}

pub fn usb_resume(DeviceId: &str) -> Result<(), String> {

	if eject_fake() {
		std::thread::sleep(std::time::Duration::from_millis(200));
		return Ok(());
	}
	if !ON.load(Ordering::Relaxed) {
		return Err(t!("Zorla durdurmak için yönetici yardımcısı gerekli: Ayarlar → Gelişmiş").to_string());
	}
	let Req = fw_elevate::Request::UsbResume(DeviceId.to_string());
	match fw_elevate::win::call(&Req) {
		Ok(Ans) if Ans == "ok" => Ok(()),
		Ok(Ans) if Ans == "declined" => Err(String::new()),
		Ok(Ans) => {
			log::warn!("admin helper: usb resume failed: {Ans}");
			Err(t!("Aygıt yeniden bağlanamadı").to_string())
		}
		Err(E) => {
			log::warn!("admin helper: usb resume call failed: {E:?}");
			Err(t!("Aygıt yeniden bağlanamadı").to_string())
		}
	}

}

pub fn toggle(On: bool, Cx: &mut App) {

	if BUSY.swap(true, Ordering::Relaxed) {
		return;
	}
	let Work = Cx.background_spawn(async move {
		let O = turn(On);
		refresh_state();
		O
	});
	Cx.spawn(async move |Cx| {
		let O = Work.await;
		if matches!(O, Outcome::Ready | Outcome::Limited | Outcome::Removed) {
			OUTDATED.store(false, Ordering::Relaxed);
		}
		*NOTE.lock() = Some(words(O));
		BUSY.store(false, Ordering::Relaxed);
		Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();

}
