#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use crate::t;
use std::path::PathBuf;

use futures::channel::oneshot;
use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_win::ctxmenu::MenuOutcome;
use fw_win::fileops::{self, Transfer};
#[cfg(windows)]
use windows::Win32::Foundation::POINT;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::folder_view::{FolderView, RenameInput};
use fw_win::ctxmenu::ExtraItem;

#[cfg(windows)]
use crate::hyperdrive::transfer::edit::{self, Edit};

#[cfg(windows)]
fn cloud_edit(
	View: WeakEntity<FolderView>, (Generation, folder): (u64, fw_core::hyperdrive::CloudPath), edit: Edit, Cx: &mut App,
) {

	use crate::status_center;
	let Address = folder.address();
	let mut Folders = std::collections::HashSet::from([Address.clone()]);
	let mut Listed = Vec::new();
	let Title = match &edit {
		Edit::Create { base: Base, .. } => format!("{Base} — {}", folder.name()),
		Edit::Rename { old: Old, new: New, dir: Dir } => {
			if *Dir {
				Folders.extend(folder.child(Old).map(|p| p.address()));
				Folders.extend(folder.child(New).map(|p| p.address()));
			}
			format!("{} — {Old} → {New}", t!("Yeniden adlandır"))
		}
		Edit::Delete(Items) => {
			for (Name, Dir) in Items {
				if let Some(p) = folder.child(Name) {
					if *Dir { Folders.insert(p.address()); }
					Listed.push(p.address());
				}
			}
			let What = if Items.len() == 1 { Items[0].0.clone() } else { crate::i18n::items(Items.len()) };
			format!("{} — {What}", t!("Siliniyor"))
		}
	};
	let Title = format!("hyperdrive · {Title}");
	let Rename = matches!(&edit, Edit::Create { .. }) && crate::settings::starts_rename_after_create(Cx.global::<crate::settings::Settings>());
	let (Tx, Rx) = std::sync::mpsc::channel();
	let Id = status_center::start_with_id(Cx, Title, move |Tracker| {
		let mut Selected = None;
		let Result = edit::run(Generation, folder, edit, &Tracker, &mut Selected);
		if let Some(Name) = Selected { let _ = Tx.send(Name); }
		Result
	}, Some(Box::new(move |IsOk, Cx| {
		if IsOk && crate::hyperdrive::is_current(Generation) && let Ok(Name) = Rx.try_recv() {
			let _ = View.update(Cx, |v, _| {
				if v.location().cloud_address() == Some(Address.as_path()) {
					v.expect_new_item_listed(Name, Rename);
				}
			});
		}
		crate::workspace::reread_cloud(&Folders, Cx);
	})));
	status_center::mark_cloud(Cx, Id);
	status_center::set_names(Cx, Id, &Listed);

}

#[cfg(windows)]
struct CloudClip {
	sequence: u32,
	generation: u64,
	paths: Vec<PathBuf>,
	kind: Transfer,
}

#[cfg(windows)]
static CLOUD_CLIP: parking_lot::Mutex<Option<CloudClip>> = parking_lot::Mutex::new(None);

#[cfg(windows)]
fn current_clip() -> parking_lot::MutexGuard<'static, Option<CloudClip>> {

	let mut Clip = CLOUD_CLIP.lock();
	if Clip.as_ref().is_some_and(|c| c.sequence != fw_win::clipboard::sequence() || !crate::hyperdrive::is_current(c.generation)) {
		*Clip = None;
	}
	Clip

}

pub(crate) fn cloud_clipboard() -> bool {

	#[cfg(windows)]
	{ current_clip().is_some() }
	#[cfg(not(windows))]
	{ false }

}

pub(crate) fn cancel_cloud_cut() -> bool {

	#[cfg(windows)]
	{
		let mut Clip = current_clip();
		if Clip.as_ref().is_some_and(|c| c.kind == Transfer::Move) {
			*Clip = None;
			return true;
		}
	}
	false

}

fn cloud_paste() -> Option<(Vec<PathBuf>, Transfer)> {

	#[cfg(windows)]
	{
		let mut Clip = current_clip();
		let c = Clip.as_ref()?;
		if c.kind == Transfer::Move {
			return Some((Clip.take()?.paths, Transfer::Move));
		}
		Some((c.paths.clone(), c.kind))
	}
	#[cfg(not(windows))]
	{ None }

}

const MENU_NEW_TAB: u32 = 1;
const MENU_PIN: u32 = 2;
const MENU_COPY_PATH: u32 = 3;
const MENU_TERMINAL: u32 = 4;
const MENU_NEW_FOLDER: u32 = 5;
const MENU_NEW_TEXT: u32 = 6;
const MENU_PASTE: u32 = 7;

const MENU_EXTRACT_HERE: u32 = 10;
const MENU_EXTRACT_TO: u32 = 11;
const MENU_ZIP: u32 = 12;
const MENU_7Z: u32 = 13;
const MENU_TAGS: u32 = 14;
const MENU_OPEN_LOCATION: u32 = 15;
const MENU_BULK_RENAME: u32 = 16;
const MENU_SHELF: u32 = 17;
const MENU_OTHER_OPEN: u32 = 18;
const MENU_OTHER_COPY: u32 = 19;
const MENU_OTHER_MOVE: u32 = 20;
const MENU_EXTRACT_SMART: u32 = 21;
const MENU_EXTRACT_PICK: u32 = 22;
const MENU_TERMINAL_ADMIN: u32 = 23;

const MENU_COPY_NAME: u32 = 26;
const MENU_COPY_STEM: u32 = 27;

const MENU_REFRESH: u32 = 29;
const MENU_CLEAR_TAGS: u32 = 30;

pub(crate) fn classic_extra_shown(Id: u32, Background: bool, Mp: &crate::settings::MenuPrefs) -> bool {
	match Id {
		MENU_NEW_TAB => Mp.open_in_new_tab,
		MENU_PIN => Mp.pin,
		MENU_COPY_PATH => Background || Mp.copy_path,
		MENU_COPY_NAME | MENU_COPY_STEM => Mp.copy_name && (Background || Mp.copy_path),
		MENU_TERMINAL | MENU_TERMINAL_ADMIN => Mp.terminal,
		MENU_EXTRACT_HERE | MENU_EXTRACT_SMART | MENU_EXTRACT_TO | MENU_EXTRACT_PICK | MENU_ZIP | MENU_7Z => Mp.compress,
		MENU_TAGS | 28u32 | MENU_CLEAR_TAGS => Mp.tags,
		MENU_SHELF => Mp.shelf,
		MENU_REFRESH => Mp.refresh,
		_ => true,
	}
}

fn classic_outcome_opens_rename(Outcome: &MenuOutcome) -> bool {
	matches!(Outcome, MenuOutcome::Rename | MenuOutcome::NewFolder | MenuOutcome::NewFile(_) | MenuOutcome::Custom(MENU_NEW_FOLDER | MENU_NEW_TEXT))
}

pub(crate) async fn settle_in_use(Paths: Vec<PathBuf>, Why: &'static str, Skip: bool, Handle: AnyWindowHandle, Cx: &mut AsyncApp) -> bool {

	use crate::prompt::Kind;
	use fw_win::lockers;
	let mut Force = false;
	loop {
		let Held = Paths.clone();
		#[cfg(windows)]
		let Asked = std::time::SystemTime::now();
		let Holdings = Cx.background_spawn(async move { lockers::holdings_within(&Held, std::time::Duration::from_secs(4)) }).await;
		let mut All: Vec<lockers::Locker> = Vec::new();
		for L in Holdings.files.iter().flat_map(|F| F.lockers.iter()).chain(Holdings.folder_lockers.iter()) {
			if !All.iter().any(|X| X.pid == L.pid) {
				All.push(L.clone());
			}
		}
		let Closable: Vec<u32> = All.iter().filter(|L| lockers::can_close(L)).map(|L| L.pid).collect();
		let Rich = in_use_rich(&Paths, &Holdings);
		let Msg = in_use_message(Why, &Holdings, single_file_target(&Paths, &Holdings));
		let mut Labels: Vec<(SharedString, Kind)> = vec![(t!("Yeniden dene").into(), Kind::Primary)];
		let CloseIx = (!Closable.is_empty()).then(|| {
			Labels.push(if Force { (t!("Zorla kapat").into(), Kind::Danger) } else { (t!("Programları kapat").into(), Kind::Normal) });
			Labels.len() - 1
		});
		Labels.push((if Skip { t!("Atla") } else { t!("İptal") }.into(), Kind::Normal));
		let Ok(Rx) = Handle.update(Cx, |_, Window, Cx| crate::prompt::pick_rich(t!("Kullanımda"), Msg, Some(Rich), Labels, Window, Cx)) else { return false };
		let Ok(Ix) = Rx.await else { return false };
		if Ix == 0 {
			return true;
		}
		if Some(Ix) != CloseIx {
			return false;
		}
		#[cfg(windows)]
		let Closable: Vec<u32> = Closable.into_iter().filter(|&p| !lockers::began_after(p, Asked)).collect();
		if Force {
			log::info!("in use: force closing {Closable:?} for {Paths:?}");
			Cx.background_spawn(async move {
				for Pid in Closable {
					if let Err(E) = lockers::end(Pid) {
						log::warn!("in use: could not end {Pid}: {E:#}");
					}
				}
				std::thread::sleep(std::time::Duration::from_millis(400));
			})
			.await;
			return true;
		}
		log::info!("in use: asking {Closable:?} to close for {Paths:?}");
		let Left = Cx
			.background_spawn(async move {
				for &Pid in &Closable {
					lockers::ask_to_close(Pid);
				}
				for _ in 0..50 {
					if !Closable.iter().any(|&p| lockers::running(p)) {
						break;
					}
					std::thread::sleep(std::time::Duration::from_millis(100));
				}
				Closable.iter().any(|&p| lockers::running(p))
			})
			.await;
		if !Left {
			return true;
		}
		Force = true;
	}

}

pub(crate) async fn ask_no_room(folder: PathBuf, Need: u64, Free: u64, Handle: AnyWindowHandle, Cx: &mut AsyncApp) -> fileops::NoRoom {

	use crate::prompt::{Kind, Rich};
	use fileops::NoRoom;
	use fw_ui::IconName as L;
	let Disk = folder.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
	let Name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string());
	let Place = folder.parent().map(|D| SharedString::from(D.display().to_string()));
	let Title = t!("{disk} üzerinde yeterli yer yok").replace("{disk}", &Disk);
	let Msg = t!("{need} gerekiyor, {free} boş.").replace("{need}", &fw_core::format::size(Need)).replace("{free}", &fw_core::format::size(Free));
	let Rich = Rich { symbol: L::HardDrive, item: (L::Folder, Name.into(), Place), list: None };
	let Labels = vec![(t!("Yeniden dene").into(), Kind::Primary), (t!("Yine de devam et").into(), Kind::Normal), (t!("İptal").into(), Kind::Normal)];
	let Ok(Rx) = Handle.update(Cx, |_, Window, Cx| crate::prompt::pick_rich(Title, Msg, Some(Rich), Labels, Window, Cx)) else { return NoRoom::Cancel };
	match Rx.await {
		Ok(0) => NoRoom::Retry,
		Ok(1) => NoRoom::Anyway,
		_ => NoRoom::Cancel,
	}

}

fn in_use_rich(Paths: &[PathBuf], Holdings: &fw_win::lockers::Holdings) -> crate::prompt::Rich {

	use fw_ui::IconName as L;
	let Some(path) = Paths.first() else { return crate::prompt::Rich { symbol: L::Lock, item: (L::File, SharedString::default(), None), list: None } };
	let mut Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
	if Paths.len() > 1 {
		Name = format!("{Name}  +{}", Paths.len() - 1);
	}
	let Place = path.parent().map(|D| SharedString::from(D.display().to_string()));
	let Icon = if path.is_dir() { L::Folder } else { L::File };
	let SingleFile = single_file_target(Paths, Holdings);
	let List = if SingleFile {
		let mut All = Holdings.folder_lockers.clone();
		All.extend(Holdings.files.iter().flat_map(|F| F.lockers.iter().cloned()));
		All.sort_by(|A, B| A.name.to_lowercase().cmp(&B.name.to_lowercase()));
		(!All.is_empty()).then(|| {
			let Rows = holder_rows(&All).into_iter().map(|(Text, End)| (L::AppWindow, SharedString::from(Text), SharedString::from(End))).collect();
			(SharedString::from(t!("Kullanan programlar")), Rows)
		})
	} else {
		let mut Rows: Vec<(fw_ui::IconName, SharedString, SharedString)> = Vec::new();
		for F in &Holdings.files {
			Rows.push((L::File, SharedString::from(blocking_display_path(Paths, &F.path)), SharedString::from(file_holders_text(&F.lockers))));
		}
		for (Text, End) in holder_rows(&Holdings.folder_lockers) {
			Rows.push((L::AppWindow, SharedString::from(Text), SharedString::from(End)));
		}
		if Rows.is_empty() {
			None
		} else {
			let Heading = if Holdings.files.is_empty() {
				t!("Kullanan programlar")
			} else if Holdings.folder_lockers.is_empty() {
				t!("Kullanımdaki dosyalar")
			} else {
				t!("Kullanımdaki dosyalar ve programlar")
			};
			Some((SharedString::from(Heading), Rows))
		}
	};
	crate::prompt::Rich { symbol: L::Lock, item: (Icon, Name.into(), Place), list: List }

}

fn single_file_target(Paths: &[PathBuf], Holdings: &fw_win::lockers::Holdings) -> bool {
	Paths.len() == 1 && Holdings.files.len() == 1 && Holdings.files[0].path == Paths[0] && Holdings.folder_lockers.is_empty()
}

fn in_use_message(Why: &str, Holdings: &fw_win::lockers::Holdings, SingleFile: bool) -> String {

	let HasHolders = !Holdings.files.is_empty() || !Holdings.folder_lockers.is_empty();
	let mut Msg = if HasHolders { Why.to_string() } else { format!("{Why}\n\n{}", t!("Onu kullanan programı ya da pencereyi kapatıp yeniden deneyin.")) };
	if !SingleFile && !Holdings.folder_lockers.is_empty() {
		Msg.push_str("\n\n");
		if Holdings.files.is_empty() {
			Msg.push_str(t!("Windows yalnızca klasörün kullanımda olduğunu bildiriyor; tam olarak hangi öğenin engellediği belirlenemedi."));
		} else {
			Msg.push_str(t!("Windows bazı programlar için yalnızca klasörü bildiriyor; bu programların hangi dosyayı açtığı belirlenemedi."));
		}
	}
	if Holdings.partial {
		Msg.push_str("\n\n");
		Msg.push_str(t!("Klasör taraması sınırlıydı; sonuçlar eksik olabilir."));
	}
	Msg

}

fn locker_label(L: &fw_win::lockers::Locker) -> String {
	if L.name.is_empty() { format!("PID {}", L.pid) } else { format!("{} (PID {})", L.name, L.pid) }
}

fn file_holders_text(Lockers: &[fw_win::lockers::Locker]) -> String {

	let mut Out: Vec<String> = Vec::new();
	for L in Lockers {
		let Label = locker_label(L);
		if !Out.contains(&Label) {
			Out.push(Label);
		}
	}
	Out.join(", ")

}

fn blocking_display_path(Targets: &[PathBuf], File: &std::path::Path) -> String {

	let FileName = || File.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| File.display().to_string());
	let Some(Root) = Targets.iter().filter(|t| File.starts_with(t) && File != t.as_path()).max_by_key(|t| t.components().count()) else {
		return FileName();
	};
	let Rel = File.strip_prefix(Root).unwrap_or(File);
	let Rel = Rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("\\");
	if Rel.is_empty() {
		FileName()
	} else if Targets.len() > 1 && Root.file_name().is_some() {
		format!("{}\\{Rel}", Root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default())
	} else {
		Rel
	}

}

fn holder_rows(Holders: &[fw_win::lockers::Locker]) -> Vec<(String, String)> {

	let mut Rows: Vec<(String, Vec<u32>)> = Vec::new();
	for L in Holders {
		let Name = if L.name.is_empty() { format!("PID {}", L.pid) } else { L.name.clone() };
		match Rows.iter_mut().find(|(n, _)| *n == Name) {
			Some((_, Pids)) => Pids.push(L.pid),
			None => Rows.push((Name, vec![L.pid])),
		}
	}
	Rows.into_iter()
		.map(|(Name, Pids)| {
			let End = if Pids.len() == 1 { format!("PID {}", Pids[0]) } else { t!("{n} işlem").replace("{n}", &Pids.len().to_string()) };
			(Name, End)
		})
		.collect()

}

pub(crate) fn archive_stem(p: &std::path::Path) -> String {

	let Name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let Lower = Name.to_lowercase();
	for Suf in [".tar.gz", ".tar.zst", ".tar.xz", ".tar.bz2", ".tgz", ".tzst", ".txz", ".tbz2", ".tbz", ".zip", ".7z", ".rar", ".iso", ".tar", ".gz", ".xz", ".zst", ".bz2"] {
		if Lower.ends_with(Suf) && Name.len() > Suf.len() && Name.is_char_boundary(Name.len() - Suf.len()) {
			return Name[..Name.len() - Suf.len()].to_string();
		}
	}
	Name

}

#[derive(Debug, Clone, Default)]
pub struct Flattened {
	pub moves: Vec<(PathBuf, PathBuf)>,
	pub removed: Vec<PathBuf>,
}

fn flatten(Dir: &std::path::Path, t: &fileops::Tracker, Rec: &mut Flattened) -> anyhow::Result<bool> {

	use std::sync::atomic::Ordering;
	let mut Files = Vec::new();
	let mut Dirs = Vec::new();
	let mut Stack = vec![Dir.to_path_buf()];
	while let Some(D) = Stack.pop() {
		for E in std::fs::read_dir(&D)?.flatten() {
			let p = E.path();
			let Ft = E.file_type()?;
			if Ft.is_dir() && !Ft.is_symlink() {
				Stack.push(p.clone());
				Dirs.push(p);
			} else if D != Dir {
				Files.push(p);
			}
		}
	}
	let Total = Files.len() as u32;
	for (I, F) in Files.iter().enumerate() {
		if t.cancel.load(Ordering::Relaxed) {
			return Ok(false);
		}
		let Name = F.file_name().unwrap_or_default().to_string_lossy().into_owned();
		(t.on_progress)(Total, I as u32, Some(Name.clone()));
		let mut Dest = Dir.join(&Name);
		let (Stem, Ext) = match Name.rfind('.') {
			Some(I) if I > 0 => (Name[..I].to_string(), Name[I..].to_string()),
			_ => (Name.clone(), String::new()),
		};
		let mut n = 2;
		while std::fs::symlink_metadata(&Dest).is_ok() {
			Dest = Dir.join(format!("{Stem} ({n}){Ext}"));
			n += 1;
		}
		std::fs::rename(F, &Dest)?;
		Rec.moves.push((F.clone(), Dest));
	}
	Dirs.sort_by_key(|D| std::cmp::Reverse(D.components().count()));
	for D in Dirs {
		if std::fs::remove_dir(&D).is_ok() {
			Rec.removed.push(D);
		}
	}
	(t.on_progress)(Total, Total, None);
	Ok(true)

}

pub(crate) fn unflatten(Rec: &Flattened) -> anyhow::Result<bool> {

	let mut Dirs = Rec.removed.clone();
	Dirs.sort_by_key(|D| D.components().count());
	for D in &Dirs {
		std::fs::create_dir_all(D)?;
	}
	let mut Failed = 0usize;
	for (Old, New) in Rec.moves.iter().rev() {
		if std::fs::symlink_metadata(Old).is_ok() || std::fs::symlink_metadata(New).is_err() {
			Failed += 1;
			continue;
		}
		if let Some(Parent) = Old.parent() {
			let _ = std::fs::create_dir_all(Parent);
		}
		if std::fs::rename(New, Old).is_err() {
			Failed += 1;
		}
	}
	anyhow::ensure!(Failed == 0, "{Failed} {}", t!("dosya eski yerine taşınamadı"));
	Ok(true)

}

pub(crate) fn reflatten(Rec: &Flattened) -> anyhow::Result<bool> {

	let mut Failed = 0usize;
	for (Old, New) in &Rec.moves {
		if New.exists() || !Old.exists() || std::fs::rename(Old, New).is_err() {
			Failed += 1;
		}
	}
	let mut Dirs = Rec.removed.clone();
	Dirs.sort_by_key(|D| std::cmp::Reverse(D.components().count()));
	for D in Dirs {
		let _ = std::fs::remove_dir(&D);
	}
	anyhow::ensure!(Failed == 0, "{Failed} {}", t!("dosya taşınamadı"));
	Ok(true)

}

fn bg(Name: &'static str, F: impl FnOnce() -> anyhow::Result<bool> + Send + 'static) {
	std::thread::Builder::new()
		.name(format!("fw-op-{Name}"))
		.spawn(move || {
			if let Err(E) = F() {
				log::warn!("{Name}: {E:#}");
			}
		})
		.ok();
}

fn clipboard_name(path: &std::path::Path) -> String {

	let path = path.to_string_lossy();
	let Tail = path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default();
	fw_core::history::redact_credentials(Tail)

}

fn clipboard_names(Items: &[(PathBuf, bool)], WithoutExtension: bool) -> String {

	let mut Text = String::new();
	for (path, IsDir) in Items {
		if !Text.is_empty() {
			Text.push_str("\r\n");
		}
		let Name = clipboard_name(path);
		Text.push_str(if WithoutExtension { fw_core::rename::split_ext(&Name, *IsDir).0 } else { &Name });
	}
	Text

}

pub(crate) fn copy_folder_name(Dir: &std::path::Path, Cx: &mut App) {
	Cx.write_to_clipboard(ClipboardItem::new_string(clipboard_name(Dir)));
}

async fn move_on_server(Urls: Vec<String>, Copies: Vec<PathBuf>, Url: String, This: WeakEntity<FolderView>, Cx: &mut AsyncApp) {

	let (Tx, Done) = oneshot::channel();
	let _ = Cx.update(|Cx| {
		crate::status_center::start(Cx, t!("Moving on the SFTP server").to_string(), move |_| {
			let r = fw_win::sftp::move_into(&Urls, &Url);
			for p in &Copies {
				let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
			}
			let _ = Tx.send(());
			r.map(|()| true).map_err(Into::into)
		});
	});
	let _ = Done.await;
	let _ = This.update(Cx, |v, Cx| v.refresh(Cx));

}

impl FolderView {
	pub fn current_dir(&self) -> Option<PathBuf> {

		if let fw_core::Location::Library { file: File, .. } = self.location() {
			return self.library_save_dir(File);
		}
		self.location().path().map(|p| p.to_path_buf())

	}

	fn library_save_dir(&self, File: &std::path::Path) -> Option<PathBuf> {
		self.library_save.as_ref().filter(|(F, _)| F == File).map(|(_, D)| D.clone())
	}

	pub(crate) fn shell_read_only(&self, Cx: &mut Context<Self>) -> bool {

		if self.location().cloud_address().is_some() {
			return true;
		}
		let Shell = matches!(self.location(), fw_core::Location::Shell { .. });
		if Shell {
			crate::shell_view::read_only_notice(Cx);
		}
		Shell

	}

	pub fn copy_to_clipboard(&mut self, kind: Transfer, _window: &mut Window, Cx: &mut Context<Self>) {

		#[cfg(windows)]
		if self.location().cloud_address().is_some() {
			let Some(Generation) = crate::hyperdrive::transfer::generation() else { return };
			let Paths = self.transfer_sources();
			if Paths.is_empty() { return }
			crate::cut_marks::cutting(None);
			let (Tx, Rx) = oneshot::channel();
			fw_win::sta::run_clipboard(move |Owner| {
				if let Ok(Sequence) = fw_win::clipboard::clear_with_sequence(Owner) {
					*CLOUD_CLIP.lock() = Some(CloudClip { sequence: Sequence, generation: Generation, paths: Paths, kind });
				}
				let _ = Tx.send(());
			});
			Cx.spawn(async move |_, Cx| {
				let _ = Rx.await;
				Cx.update(|Cx| Cx.refresh_windows());
			}).detach();
			return;
		}
		if matches!(self.location(), fw_core::Location::Shell { .. }) {
			crate::shell_view::copy_items(Cx, self.selection_shell(), kind == fw_win::fileops::Transfer::Move);
			return;
		}
		let Paths = self.selection_paths();
		if Paths.is_empty() {
			return;
		}
		if Paths.first().is_some_and(|p| fw_win::ftp::is_remote(p)) {
			crate::shell_view::copy_ftp(Cx, self.ftp_items(&Paths), kind == Transfer::Move);
			return;
		}
		let InArchive = self.current_dir().is_some_and(|D| crate::archive_view::is_browsable_path(&D));
		if InArchive {
			crate::archive_view::copy_items(Cx, Paths);
			return;
		}
		crate::cut_marks::cutting((kind == Transfer::Move).then_some(Paths.as_slice()));
		Cx.notify();
		fw_win::sta::run_clipboard(move |Owner| match fw_win::clipboard::set_files(Owner, &Paths, kind) {
			Ok(_) => crate::cut_marks::written(&Paths),
			Err(E) => {
				crate::cut_marks::cutting(None);
				log::warn!("clipboard: {E:#}");
			}
		});

	}

	pub fn show_lockers(&mut self, Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) {

		if Paths.is_empty() {
			return;
		}
		Cx.spawn_in(Window, async move |_, Cx| {
			let Found = Cx.background_spawn(async move { fw_win::lockers::who_holds(&Paths) }).await;
			let _ = Cx.update(|Window, Cx| {
				let (Title, Text) = match Found {
					Ok(List) if List.is_empty() => (t!("Kullanan program yok"), t!("Bu öğeleri şu anda açık tutan bir program yok.").to_string()),
					Ok(List) => (
						t!("Bu öğeleri kullanan programlar"),
						List.iter().map(|L| if L.name.is_empty() { format!("PID {}", L.pid) } else { format!("{}  (PID {})", L.name, L.pid) }).collect::<Vec<_>>().join("\n"),
					),
					Err(E) => {
						log::warn!("lockers: {E:#}");
						(t!("Kullanan programlar"), t!("Windows bunu şu anda söyleyemedi.").to_string())
					}
				};
				crate::prompt::notice(Title, Text, Window, Cx);
			});
		})
		.detach();

	}

	pub(crate) fn copy_names(&self, WithoutExtension: bool, Cx: &mut Context<Self>) {

		let Items = self.name_selection(Cx);
		if !Items.is_empty() {
			Cx.write_to_clipboard(ClipboardItem::new_string(clipboard_names(&Items, WithoutExtension)));
		} else if let Some(Dir) = self.current_dir() {
			copy_folder_name(&Dir, Cx);
		}

	}

	pub fn copy_path(&mut self, Cx: &mut Context<Self>) {
		self.copy_path_with(false, Cx)
	}

	pub fn copy_path_with(&mut self, Quoted: bool, Cx: &mut Context<Self>) {

		let Paths = self.selection_paths();
		let Q = |s: String| if Quoted { format!("\"{s}\"") } else { s };
		let Text = if Paths.is_empty() {
			self.current_dir().map(|D| Q(D.to_string_lossy().into_owned())).unwrap_or_default()
		} else {
			Paths.iter().map(|p| Q(p.display().to_string())).collect::<Vec<_>>().join("\r\n")
		};
		Cx.write_to_clipboard(ClipboardItem::new_string(Text));

	}

	pub fn rotate_selection(&mut self, Clockwise: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Paths: Vec<PathBuf> = self
			.selection_paths()
			.into_iter()
			.filter(|p| fw_win::rotate::can_rotate(p) && crate::archive_view::split(p).is_none())
			.collect();
		if Paths.is_empty() {
			return;
		}
		let Task = Cx.background_spawn(async move {
			let mut Errors = Vec::new();
			for p in &Paths {
				if let Err(E) = fw_win::rotate::rotate(p, Clockwise) {
					Errors.push(format!("{}: {E:#}", p.file_name().unwrap_or_default().to_string_lossy()));
				}
			}
			Errors
		});
		Cx.spawn_in(Window, async move |This, Cx| {
			let Errors = Task.await;
			let _ = This.update_in(Cx, |v, Window, Cx| {
				if matches!(v.location(), fw_core::Location::Tag(_)) {
					v.refresh(Cx);
				} else {
					v.soft_reload(Cx);
				}
				if !Errors.is_empty() {
					log::warn!("rotate: {}", Errors.join("; "));
					crate::prompt::show(
						t!("Döndürülemedi"),
						Some(Errors.join("
")),
						None,
						vec![crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, |_, _, _| Ok(()))],
						Window,
						Cx,
					);
				}
			});
		})
		.detach();

	}

	pub(crate) fn ftp_items(&self, Paths: &[PathBuf]) -> Vec<(String, bool)> {
		Paths
			.iter()
			.map(|p| {
				let Name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
				let IsDir = self.entries.iter().any(|E| *E.name == *Name && E.is_dir());
				(p.to_string_lossy().replace('\\', "/"), IsDir)
			})
			.collect()
	}

	fn delete_on_ftp(&mut self, Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) {

		let Items = self.ftp_items(&Paths);
		let What = if Paths.len() == 1 { format!("\"{}\"", fw_core::history::display_name(&Paths[0])) } else { crate::i18n::items(Paths.len()) };
		let View = Cx.entity().downgrade();
		crate::prompt::show(
			t!("Kalıcı olarak silinsin mi?"),
			Some(format!("{What} {}", t!("geri alınamayacak şekilde silinecek."))),
			None,
			vec![
				crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
					let (Items, View) = (Items.clone(), View.clone());
					let title = format!("{} {}", t!("Kalıcı olarak siliniyor:"), crate::i18n::items(Items.len()));
					crate::status_center::start_with(
						Cx,
						title,
						move |_| {
							for (url, is_dir) in &Items {
								fw_win::remote::delete(url, *is_dir)?;
							}
							Ok(true)
						},
						Some(Box::new(move |_, Cx| {
							let _ = View.update(Cx, |v, Cx| v.refresh(Cx));
						})),
					);
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	pub(crate) fn shell_dest(&self) -> Option<PathBuf> {
		match self.location() {
			fw_core::Location::Shell { parsing: Parsing, .. } => Some(PathBuf::from(Parsing)),
			_ => None,
		}
	}

	fn paste_into_shell(&mut self, Dest: PathBuf, Cx: &mut Context<Self>) {

		let (Tx, Rx) = oneshot::channel();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::get_files(Owner).map_err(|E| log::warn!("paste: {E:#}")).ok().flatten());
		});
		Cx.spawn(async move |This, Cx| {
			let Ok(Some((Paths, kind))) = Rx.await else { return };
			let Cut = Paths.clone();
			let _ = Cx.update(|Cx| {
				crate::status_center::transfer_then(Cx, kind, Paths, Dest, move |Arrived, Cx| {
					if !Arrived.is_empty() {
						crate::cut_marks::pasted(kind, &Cut);
					}
					let _ = This.update(Cx, |v, Cx| v.refresh(Cx));
				})
			});
		})
		.detach();

	}

	fn delete_in_shell(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Items = self.selection_shell();
		if Items.is_empty() {
			return;
		}
		let What = if Items.len() == 1 { format!("\"{}\"", Items[0].name) } else { crate::i18n::items(Items.len()) };
		let Paths: Vec<PathBuf> = Items.iter().map(|c| c.fs_path.clone().unwrap_or_else(|| PathBuf::from(&c.parsing))).collect();
		let View = Cx.entity().downgrade();
		if self.tc_on && Cx.global::<crate::settings::Settings>().tc_confirm_ops {
			let Names: Vec<String> = Items.iter().map(|c| c.name.clone()).collect();
			let Gone: std::collections::HashSet<String> = Paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
			crate::tc_confirm::show_delete_named(
				Names,
				true,
				move |Cx| {
					let (View, Gone) = (View.clone(), Gone.clone());
					crate::status_center::delete_in_shell(Cx, Paths.clone(), move |IsOk, Cx| {
						let _ = View.update(Cx, |v, Cx| if IsOk { v.remove_shell_items(&Gone, Cx) } else { v.refresh(Cx) });
					});
				},
				Window,
				Cx,
			);
			return;
		}
		crate::prompt::show(
			t!("Kalıcı olarak silinsin mi?"),
			Some(format!("{What} {}", t!("geri alınamayacak şekilde silinecek."))),
			None,
			vec![
				crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
					let View = View.clone();
					let Gone: std::collections::HashSet<String> = Paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
					crate::status_center::delete_in_shell(Cx, Paths.clone(), move |IsOk, Cx| {
						let _ = View.update(Cx, |v, Cx| if IsOk { v.remove_shell_items(&Gone, Cx) } else { v.refresh(Cx) });
					});
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	pub fn paste(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if let Some(Dir) = self.location().cloud_address().map(std::path::Path::to_path_buf) {
			if !self.loading && self.error.is_none() { self.paste_to(Dir, Window, Cx); }
			return;
		}
		if let Some(Dest) = self.shell_dest() {
			self.paste_into_shell(Dest, Cx);
			return;
		}
		if self.shell_read_only(Cx) {
			return;
		}
		let Some(Dir) = self.current_dir() else { return };
		self.paste_to(Dir, Window, Cx);

	}

	pub fn paste_into_selected(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.location().cloud_address().is_some() {
			if self.selected_is_single_dir() && let Some(Dir) = self.transfer_sources().into_iter().next() {
				self.paste_to(Dir, Window, Cx);
			} else {
				self.paste(Window, Cx);
			}
			return;
		}
		if self.shell_read_only(Cx) {
			return;
		}
		let Target = if self.selected_is_single_dir() { self.selection_paths().into_iter().next() } else { None };
		match Target.or_else(|| self.current_dir()) {
			Some(Dir) => self.paste_to(Dir, Window, Cx),
			None => {}
		}

	}

	pub fn paste_shortcuts(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		if self.shell_read_only(Cx) {
			return;
		}
		let Some(Dir) = self.current_dir() else { return };
		if fw_win::ftp::is_remote(&Dir) {
			return;
		}
		let (Tx, Rx) = oneshot::channel();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::get_files(Owner).map_err(|E| log::warn!("paste: {E:#}")).ok().flatten());
		});
		Cx.spawn(async move |This, Cx| {
			let Ok(Some((Paths, _))) = Rx.await else { return };
			Cx.background_spawn(async move { make_shortcuts(&Paths, &Dir) }).await;
			let _ = This.update(Cx, |v, Cx| v.refresh(Cx));
		})
		.detach();

	}

	pub(crate) fn paste_to(&mut self, Dir: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		let Origin = Window.window_handle();
		if fw_win::sftp::is_sftp(&Dir) {
			let Url = Dir.to_string_lossy().into_owned();
			if let Some(Urls) = crate::shell_view::take_pending_server_cut(&Url) {
				Cx.spawn(async move |This, Cx| move_on_server(Urls, Vec::new(), Url, This, Cx).await).detach();
				return;
			}
		}
		if crate::archive_view::copy_pending() {
			Cx.spawn(async move |This, Cx| {
				while crate::archive_view::copy_pending() {
					Cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
				}
				let _ = This.update(Cx, |v, Cx| v.paste_now(Dir, Origin, Cx));
			})
			.detach();
			return;
		}
		self.paste_now(Dir, Origin, Cx);

	}

	fn paste_now(&mut self, Dir: PathBuf, Origin: AnyWindowHandle, Cx: &mut Context<Self>) {

		let (Tx, Rx) = oneshot::channel();
		let Server = fw_win::ftp::is_remote(&Dir);
		fw_win::sta::run_clipboard(move |Owner| {
			let Private = if Server { None } else { cloud_paste() };
			let _ = Tx.send(Private.or_else(|| fw_win::clipboard::get_files(Owner).map_err(|E| log::warn!("paste: {E:#}")).ok().flatten()));
		});
		if fw_core::hyperdrive::is_cloud(&Dir) {
			Cx.spawn(async move |_, Cx| {
				if let Ok(Some((Paths, kind))) = Rx.await {
					let Cut = Paths.clone();
					Cx.update(|Cx| crate::status_center::transfer_paste(Cx, Origin, kind, Paths, Dir, move |Arrived, _| {
						if !Arrived.is_empty() && !Cut.iter().any(|p| fw_core::hyperdrive::is_cloud(p)) {
							crate::cut_marks::pasted(kind, &Cut);
						}
					}));
				}
			}).detach();
			return;
		}
		if fw_win::ftp::is_remote(&Dir) {
			let Url = Dir.to_string_lossy().into_owned();
			Cx.spawn(async move |This, Cx| {
				if let Ok(Some((Paths, kind))) = Rx.await {
					if let Some(Urls) = crate::shell_view::take_server_cut(&Paths, &Url) {
						move_on_server(Urls, Paths, Url, This, Cx).await;
						return;
					}
					let _ = Cx.update(|Cx| crate::status_center::transfer(Cx, kind, Paths, Dir));
				}
			})
			.detach();
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Clip = Rx.await.ok().flatten();
			if Clip.is_none() && !fw_win::vfiles::clipboard_has() {
				let (Ctx, Crx) = oneshot::channel();
				fw_win::sta::run_clipboard(move |Owner| {
					let _ = Ctx.send(fw_win::clipboard::get_content(Owner).map_err(|E| log::warn!("paste: {E:#}")).ok().flatten());
				});
				let Ok(Some(Made)) = Crx.await else { return };
				let _ = Cx.update(|Cx| {
					if let Pasted::Text(Text) = &Made {
						let Picking = This
							.update(Cx, |v, Cx| {
								let Picking = v.is_picking();
								if Picking {
									Cx.emit(crate::folder_view::FolderEvent::PickerText(Text.clone()));
								}
								Picking
							})
							.unwrap_or(false);
						if Picking {
							return;
						}
					}
					if let Pasted::Text(Text) = &Made
						&& crate::hyperdownload::is_link(Text.trim())
						&& crate::addons::installed(crate::hyperdownload::ID).is_some()
					{
						crate::hyperdownload::offer_pasted_link(Text.trim().to_string(), Dir.clone(), Cx);
						return;
					}
					if !matches!(&Made, Pasted::Text(t) if t.trim().is_empty()) {
						paste_as_file(Made, Dir.clone(), This.clone(), Cx);
					}
				});
				return;
			}
			let _ = Cx.update(|Cx| {
				let Here = Dir.clone();
				let Select = move |Arrived: Vec<PathBuf>, Cx: &mut App| {
					let Names: Vec<String> = Arrived.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
					let _ = This.update(Cx, |v, Cx| {
						if v.current_dir().as_deref() == Some(Here.as_path()) {
							v.select_when_listed(Names, Cx);
						}
					});
				};
				match Clip {
					Some((Paths, kind)) if Paths.iter().any(|p| fw_core::hyperdrive::is_cloud(p)) => {
						crate::status_center::transfer_paste(Cx, Origin, kind, Paths, Dir, Select);
					}
					Some((Paths, _)) if Paths.iter().any(|p| fw_win::recycle::in_bin(p)) => {
						let Target = fw_win::ctxmenu::ShellTarget::Background(Dir.clone());
						fw_win::sta::run(move |Owner| {
							if let Err(E) = fw_win::ctxmenu::invoke_verb(Owner, &Target, "paste", (0, 0)) {
								log::warn!("paste from the Recycle Bin: {E:#}");
							}
						});
					}
					Some((Paths, _)) if Paths.iter().any(|p| !p.is_absolute()) => {
						log::info!("paste: the clipboard names {} item(s) without a folder; Windows' own paste takes it", Paths.len());
						let Target = fw_win::ctxmenu::ShellTarget::Background(Dir.clone());
						fw_win::sta::run(move |Owner| {
							if let Err(E) = fw_win::ctxmenu::invoke_verb(Owner, &Target, "paste", (0, 0)) {
								log::warn!("paste of items without a folder: {E:#}");
							}
						});
					}
					Some((Paths, kind)) => {
						let Cut = Paths.clone();
						crate::status_center::transfer_paste(Cx, Origin, kind, Paths, Dir, move |Arrived, Cx| {
							if !Arrived.is_empty() {
								crate::cut_marks::pasted(kind, &Cut);
							}
							Select(Arrived, Cx)
						})
					}
					None => crate::status_center::paste_virtual_with_owner(Cx, Some(Origin), Dir, Select),
				}
			});
		})
		.detach();

	}

	pub fn duplicate_selected(&mut self, Cx: &mut Context<Self>) {

		if self.shell_read_only(Cx) {
			return;
		}
		let Some(Dir) = self.current_dir() else { return };
		if fw_win::ftp::is_remote(&Dir) || crate::archive_view::split(&Dir).is_some() {
			return;
		}
		let Paths = self.selection_paths();
		if Paths.is_empty() {
			return;
		}
		let This = Cx.entity().downgrade();
		let Here = Dir.clone();
		crate::status_center::transfer_then(Cx, Transfer::Copy, Paths, Dir, move |Arrived, Cx| {
			let mut Names: Vec<String> = Arrived.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
			let _ = This.update(Cx, |v, Cx| {
				if v.current_dir().as_deref() != Some(Here.as_path()) {
					return;
				}
				if Names.len() == 1 {
					v.expect_new_item(Names.pop(), true, Cx);
				} else {
					v.select_when_listed(Names, Cx);
				}
			});
		});

	}

	pub fn to_other_pane(&mut self, kind: Transfer, Cx: &mut Context<Self>) {

		if !self.dual || self.renaming.is_some() {
			return;
		}
		let Paths = self.transfer_sources();
		if !Paths.is_empty() {
			Cx.emit(crate::folder_view::FolderEvent::ToOtherPane(kind, Paths));
		}

	}

	pub fn delete_selected(&mut self, Permanent: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		#[cfg(windows)]
		if self.location().cloud_address().is_some() {
			let Some(Target) = self.cloud_target() else { return };
			let Items = self.cloud_selection();
			if Items.is_empty() { return }
			let What = if Items.len() == 1 { format!("“{}”", Items[0].0) } else { crate::i18n::items(Items.len()) };
			let mut Message = format!("{What} — {}\n\n{}", Target.1.address().display(), t!("Silinen öğeler Windows Geri Dönüşüm Kutusu'na taşınmaz. Bu işlem foldwick içinde geri alınamaz."));
			if Items.iter().any(|(_, Dir)| *Dir) {
				Message.push(' ');
				Message.push_str(t!("Seçili klasörlerin tüm içeriği de silinecek."));
			}
			let View = Cx.entity().downgrade();
			crate::prompt::show(t!("hyperdrive üzerinden silinsin mi?"), Some(Message), None, vec![
				crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
					cloud_edit(View.clone(), Target.clone(), Edit::Delete(Items.clone()), Cx);
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			], Window, Cx);
			return;
		}
		if self.shell_dest().is_some() {
			self.delete_in_shell(Window, Cx);
			return;
		}
		if !Permanent && matches!(self.location(), fw_core::Location::Downloads) {
			if let Some(Dv) = self.downloads.clone() {
				Dv.update(Cx, |v, Cx| {
					v.delete_selected(Window, Cx);
				});
			}
			return;
		}
		let Paths = match (self.location(), self.analysis()) {
			(fw_core::Location::DiskUsage(_), Some(Dv)) => Dv.read(Cx).selected_paths(),
			_ => self.selection_paths(),
		};
		self.delete_paths(Paths, Permanent, Window, Cx);

	}

	pub(crate) fn delete_will_ask(&self, Paths: &[PathBuf], Permanent: bool, Cx: &App) -> bool {

		let s = Cx.global::<crate::settings::Settings>();
		let Device = Paths.iter().any(|p| fw_win::fileops::device_named(p));
		let Permanent = Permanent || Device || Paths.first().is_some_and(|p| fw_win::localized::is_network(p)) || !s.delete_to_bin;
		delete_asks(self.tc_on && s.tc_confirm_ops, Device, Permanent, s.confirm_delete, fw_win::recycle_settings::windows_asks_before_recycling)

	}

	pub fn delete_paths(&mut self, Paths: Vec<PathBuf>, Permanent: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if Paths.is_empty() {
			return;
		}
		if fw_win::ftp::is_remote(&Paths[0]) {
			self.delete_on_ftp(Paths, Window, Cx);
			return;
		}
		let Inside = |p: &PathBuf| crate::archive_view::split_inside(p);
		if let Some((Archive, _)) = Inside(&Paths[0]) {
			let Inners: Vec<String> = Paths
				.iter()
				.filter_map(|p| Inside(p).filter(|(A, _)| *A == Archive))
				.map(|(_, I)| I.to_string_lossy().replace('\\', "/"))
				.collect();
			let What = if Inners.len() == 1 { format!("\"{}\"", Inners[0].rsplit('/').next().unwrap_or_default()) } else { crate::i18n::items(Inners.len()) };
			crate::prompt::show(
				t!("Arşivden silinsin mi?"),
				Some(format!("{What} {}", t!("arşivden kalıcı olarak silinecek."))),
				None,
				vec![
					crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
						crate::archive_view::delete_inside(Cx, Archive.clone(), Inners.clone());
						Ok(())
					}),
					crate::prompt::Button::cancel(),
				],
				Window,
				Cx,
			);
			return;
		}
		let Device = Paths.iter().any(|p| fw_win::fileops::device_named(p));
		let Permanent = Permanent || Device || fw_win::localized::is_network(&Paths[0]) || !Cx.global::<crate::settings::Settings>().delete_to_bin;
		let Ask = delete_asks(false, Device, Permanent, Cx.global::<crate::settings::Settings>().confirm_delete, fw_win::recycle_settings::windows_asks_before_recycling);
		if self.tc_on && Cx.global::<crate::settings::Settings>().tc_confirm_ops {
			let Listed = Paths.clone();
			crate::tc_confirm::show_delete(&Listed, Permanent, move |Cx| crate::status_center::delete(Cx, Paths.clone(), Permanent), Window, Cx);
			return;
		}
		if !Ask {
			crate::status_center::delete(Cx, Paths, Permanent);
			return;
		}
		let What = if Paths.len() == 1 {
			format!("\"{}\"", fw_core::history::display_name(&Paths[0]))
		} else {
			crate::i18n::items(Paths.len())
		};
		let (Title, Msg) = if Permanent {
			(t!("Kalıcı olarak silinsin mi?"), format!("{What} {}", t!("geri alınamayacak şekilde silinecek.")))
		} else {
			(t!("Geri dönüşüm kutusuna taşınsın mı?"), format!("{What} {}", t!("geri dönüşüm kutusuna taşınacak.")))
		};
		let Msg = if Device { format!("{Msg} {}", t!("An item named like a Windows device (such as \"nul\") cannot go to the Recycle Bin.")) } else { Msg };
		crate::prompt::show(
			Title,
			Some(Msg),
			None,
			vec![
				crate::prompt::Button::new(t!("Sil"), if Permanent { crate::prompt::Kind::Danger } else { crate::prompt::Kind::Primary }, move |_, _, Cx| {
					crate::status_center::delete(Cx, Paths.clone(), Permanent);
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	pub fn create_new(&mut self, folder: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if let fw_core::Location::Shell { parsing: Parsing, .. } = self.location().clone() {
			if folder {
				self.ask_device_folder(Parsing, Window, Cx);
			} else {
				self.shell_read_only(Cx);
			}
			return;
		}
		self.create_new_here(folder, Cx);

	}

	pub fn create_many_folders(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.shell_read_only(Cx) {
			return;
		}
		let Some(Dir) = self.current_dir() else { return };
		if crate::archive_view::split(&Dir).is_some() || fw_win::ftp::is_remote(&Dir) {
			return;
		}
		let Me = Cx.entity().downgrade();
		crate::new_folders::show(
			Dir,
			std::rc::Rc::new(move |Cx| {
				let _ = Me.update(Cx, |v, Cx| v.refresh(Cx));
			}),
			Window,
			Cx,
		);

	}

	fn ask_device_folder(&mut self, Parsing: String, Window: &mut Window, Cx: &mut Context<Self>) {

		let Taken: Vec<String> = self.entries.iter().map(|E| E.name.to_lowercase()).collect();
		let Me = Cx.entity().downgrade();
		crate::prompt::show(
			t!("Yeni klasör"),
			None,
			Some((t!("Yeni klasör").to_string(), String::new())),
			vec![
				crate::prompt::Button::new(t!("Oluştur"), crate::prompt::Kind::Primary, move |typed, _, Cx| {
					let name = typed.unwrap_or_default().trim().to_string();
					fw_core::rename::validate(&name).map_err(|E| E.to_string())?;
					if Taken.contains(&name.to_lowercase()) {
						return Err(t!("Bu adda bir öğe zaten var. Başka bir ad deneyin.").to_string());
					}
					let (Parsing, made, Me) = (Parsing.clone(), name.clone(), Me.clone());
					crate::status_center::start_with(
						Cx,
						t!("Yeni klasör").to_string(),
						move |_| fileops::new_folder_in_shell(&Parsing, &made),
						Some(Box::new(move |_, Cx| {
							let _ = Me.update(Cx, |v, Cx| v.refresh(Cx));
						})),
					);
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	pub fn create_new_here(&mut self, folder: bool, Cx: &mut Context<Self>) {

		#[cfg(windows)]
		if self.location().cloud_address().is_some() {
			let Some(Target) = self.cloud_target() else { return };
			let Base = if folder { t!("Yeni klasör") } else { t!("Yeni metin belgesi") }.to_string();
			cloud_edit(Cx.entity().downgrade(), Target, Edit::Create { base: Base, dir: folder }, Cx);
			return;
		}
		if self.shell_read_only(Cx) {
			return;
		}
		let Some(Dir) = self.current_dir() else { return };
		let OpenRename = crate::settings::starts_rename_after_create(&Cx.global::<crate::settings::Settings>());
		if let Some((Archive, Inner)) = crate::archive_view::split(&Dir) {
			let Taken: Vec<String> = self.entries.iter().map(|E| E.name.to_string()).collect();
			let Inner = Inner.to_string_lossy().replace('\\', "/").trim_matches('/').to_string();
			if folder {
				let Name = crate::archive_view::unique_name(t!("Yeni klasör"), "", &Taken);
				crate::archive_view::mkdir_inside(Cx, Archive, Inner, Name.clone());
				self.expect_new_item_listed(Name, OpenRename);
			} else {
				let Name = crate::archive_view::unique_name(t!("Yeni metin belgesi"), ".txt", &Taken);
				let Tmp = std::env::temp_dir().join(format!("foldwick-new-{}", std::process::id()));
				let File = Tmp.join(&Name);
				if std::fs::create_dir_all(&Tmp).and_then(|_| std::fs::write(&File, b"")).is_ok() {
					crate::archive_view::add_into(Cx, Archive, std::path::PathBuf::from(Inner), vec![File]);
					self.expect_new_item_listed(Name, OpenRename);
				}
			}
			return;
		}
		let Name = if folder { t!("Yeni klasör") } else { t!("Yeni metin belgesi") }.to_string();
		if fw_win::ftp::is_remote(&Dir) {
			let Taken: Vec<String> = self.entries.iter().map(|E| E.name.to_lowercase()).collect();
			let Ext = if folder { "" } else { ".txt" };
			let mut Pick = format!("{Name}{Ext}");
			let mut n = 2;
			while Taken.contains(&Pick.to_lowercase()) {
				Pick = format!("{Name} ({n}){Ext}");
				n += 1;
			}
			let Url = Dir.to_string_lossy().replace('\\', "/");
			let Task = Cx.background_spawn(async move {
				if folder {
					return fw_win::remote::make_dir(&Url, &Pick).map(|()| Pick);
				}
				let mut Pick = Pick;
				loop {
					match fw_win::remote::new_file(&Url, &Pick) {
						Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => {
							Pick = format!("{Name} ({n}){Ext}");
							n += 1;
						}
						r => return r.map(|()| Pick),
					}
				}
			});
			Cx.spawn(async move |This, Cx| {
				match Task.await {
					Ok(Pick) => {
						let _ = This.update(Cx, |v, Cx| v.expect_new_item(Some(Pick), OpenRename, Cx));
					}
					Err(E) => log::warn!("ftp: new item: {E}"),
				}
			})
			.detach();
			return;
		}
		let Task = Cx.background_spawn(async move {
			if folder { fileops::new_folder(&Dir, &Name) } else { fileops::new_text_file(&Dir, &Name) }
		});
		Cx.spawn(async move |This, Cx| {
			match Task.await {
				Ok(path) => {
					crate::undo::push(crate::undo::UndoOp::Created { path: path.clone() });
					let Name = path.file_name().map(|n| n.to_string_lossy().into_owned());
					let _ = This.update(Cx, |v, Cx| {
						v.expect_new_item(Name, OpenRename, Cx);
					});
				}
				Err(E) => tell_new_item_failed(E, Cx),
			}
		})
		.detach();

	}

	pub fn folder_with_selection(&mut self, Items: Vec<PathBuf>, Cx: &mut Context<Self>) {

		let Some(Dir) = self.current_dir() else { return };
		if Items.is_empty() {
			return;
		}
		let Name = t!("Yeni klasör").to_string();
		let Task = Cx.background_spawn(async move { fileops::new_folder(&Dir, &Name) });
		Cx.spawn(async move |This, Cx| {
			match Task.await {
				Ok(folder) => {
					let Name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
					let _ = This.update(Cx, |v, Cx| {
						crate::status_center::transfer(Cx, Transfer::Move, Items, folder.clone());
						v.expect_new_item(Name, true, Cx);
					});
				}
				Err(E) => tell_new_item_failed(E, Cx),
			}
		})
		.detach();

	}
}

fn tell_new_item_failed(E: anyhow::Error, Cx: &mut AsyncApp) {

	let Text = format!("{}: {}", t!("Yeni öğe oluşturulamadı"), crate::shellless::op_failure_text(&E));
	log::warn!("new item: {E:#}");
	let _ = Cx.update(|Cx| {
		if let Some(W) = Cx.active_window() {
			let _ = W.update(Cx, |_, Window, Cx| crate::prompt::notice(t!("Yeni"), Text, Window, Cx));
		}
	});

}

fn confirm_extension_change(Old: &str, New: &str, Dir: bool, Window: &mut Window, Cx: &mut App) -> Option<oneshot::Receiver<bool>> {

	let Ext = |n: &str| std::path::Path::new(n).extension().map(|E| E.to_string_lossy().to_lowercase());
	if Cx.global::<crate::settings::Settings>().warn_extension_change && !Dir && Ext(Old).is_some() && Ext(Old) != Ext(New) {
		let Msg = t!("Dosya adı uzantısını değiştirirseniz dosya kullanılamaz hale gelebilir. Değiştirmek istediğinizden emin misiniz?").to_string();
		Some(crate::prompt::ask(t!("Dosya adı uzantısı"), Msg, Window, Cx))
	} else {
		None
	}

}

impl FolderView {

	pub fn flatten_folder(&mut self, Dir: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		let Name = fw_core::history::display_name(&Dir);
		crate::prompt::show(
			t!("Klasör düzleştirilsin mi?"),
			Some(format!("{} \"{Name}\" {}", t!("Alt klasörlerdeki tüm dosyalar"), t!("içine taşınır ve boş kalan alt klasörler silinir."))),
			None,
			vec![
				crate::prompt::Button::new(t!("Düzleştir"), crate::prompt::Kind::Primary, move |_, _, Cx| {
					let Dir = Dir.clone();
					crate::status_center::start(Cx, format!("{} {Name}", t!("Düzleştiriliyor:")), move |t| {
						let mut rec = Flattened::default();
						let r = flatten(&Dir, &t, &mut rec);
						if !rec.moves.is_empty() || !rec.removed.is_empty() {
							crate::undo::push(crate::undo::UndoOp::Flattened { dir: Dir.clone(), rec });
						}
						r
					});
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	pub fn begin_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.location().cloud_address().is_some() {
			#[cfg(windows)]
			if self.cloud_target().is_none() || self.selected.len() > 1 { return }
		} else if self.shell_read_only(Cx) {
			return;
		}
		let Some(Ei) = self.cursor_entry() else { return };
		let E = self.entry(Ei);
		let Name = match self.hidden_extension(Ei, Cx) {
			Some(_) => E.name[..E.stem_len()].to_string(),
			None => E.name.to_string(),
		};
		let SelEnd = if E.is_dir() { Name.len() } else { E.stem_len().min(Name.len()) };
		let (Name, NameAt) = crate::rtl::edit_text(&Name);
		let (Input, Sub) = if self.uses_multiline_rename() {
			let MaxRows = self.grid_rename_max_rows();
			let Inp = Cx.new(|Cx| crate::text_menu::rename_area(Name, MaxRows, Window, Cx));
			let Sub = Cx.subscribe_in(&Inp, Window, |This, State, Ev: &InputEvent, Window, Cx| match Ev {
				InputEvent::Change => {
					crate::rtl::keep_edit_isolate(State, Window, Cx);
				}
				InputEvent::PressEnter { .. } => This.commit_rename(Window, Cx),
				InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => This.commit_rename(Window, Cx),
				_ => {}
			});
			(RenameInput::Multi(Inp), Sub)
		} else {
			let Inp = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Name));
			let Sub = Cx.subscribe_in(&Inp, Window, |This, State, Ev: &InputEvent, Window, Cx| match Ev {
				InputEvent::Change => {
					crate::rtl::keep_edit_isolate(State, Window, Cx);
					Cx.notify();
				}
				InputEvent::PressEnter { .. } => This.commit_rename(Window, Cx),
				InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => This.commit_rename(Window, Cx),
				_ => {}
			});
			(RenameInput::Single(Inp), Sub)
		};
		Input.focus(Window, Cx);
		Input.set_selected_range(NameAt..NameAt + SelEnd, Cx);
		self.set_renaming(Some((Ei, Input)), Some(Sub));
		Cx.notify();

	}

	pub fn commit_rename_if_open(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.multi.is_some() {
			if !crate::fluent_menu::is_open(Cx) {
				self.commit_multi_rename(Window, Cx);
			}
			return;
		}
		if self.renaming.is_some() && !crate::fluent_menu::is_open(Cx) {
			self.commit_rename(Window, Cx);
		}

	}

	pub fn cancel_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.cancel_multi_rename();
		self.set_renaming(None, None);
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub(crate) fn hidden_extension(&self, Ei: u32, Cx: &App) -> Option<String> {

		let Ext = crate::folder_view::ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
		hidden_ext_for(self.entry(Ei), Ext)

	}

	pub fn commit_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		self.commit_rename_quietly(Window, Cx);
	}

	pub(crate) fn commit_rename_quietly(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		if self.multi.is_some() {
			self.commit_multi_rename(Window, Cx);
			return false;
		}
		let Some((Ei, Input)) = self.renaming.take() else { return false };
		let Typed = crate::rtl::strip_edit_marks(&crate::folder_view::strip_rename_newlines(&Input.value(Cx))).trim().to_string();
		let Typed = if Cx.global::<crate::settings::Settings>().fix_name_characters { fw_core::rename::tidy_name(&Typed) } else { Typed };
		let NewName = match self.hidden_extension(Ei, Cx) {
			Some(Ext) if !Typed.is_empty() => format!("{Typed}{Ext}"),
			_ => Typed,
		};
		let Old = self.entry(Ei).name.to_string();
		self.set_renaming(None, None);
		Window.focus(&self.focus, Cx);
		const INVALID: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
		if NewName.contains(INVALID) || NewName.ends_with('.') {
			let Title = crate::t!("Yeniden adlandır").to_string();
			let Msg = format!("{}\n\n{}", NewName, crate::t!("Dosya adı şu karakterleri içeremez: \\ / : * ? \" < > | ve nokta ile bitemez."));
			crate::prompt::notice(Title, Msg, Window, Cx);
			Cx.notify();
			return false;
		}
		#[cfg(windows)]
		if self.location().cloud_address().is_some() {
			Cx.notify();
			let Some(Target) = self.cloud_target() else { return false };
			if NewName.is_empty() || NewName == Old { return true }
			let Dir = self.entry(Ei).is_dir();
			let Confirm = confirm_extension_change(&Old, &NewName, Dir, Window, Cx);
			Cx.spawn(async move |This, Cx| {
				if let Some(Reply) = Confirm && !Reply.await.unwrap_or(false) { return }
				let edit = Edit::Rename { old: Old, new: NewName, dir: Dir };
				let _ = Cx.update(|Cx| cloud_edit(This, Target, edit, Cx));
			}).detach();
			return false;
		}
		if !NewName.is_empty() && NewName != Old {
			let FromPath = self.parent_of(Ei).map(|D| D.join(&Old));
			if let Some((Archive, Inner)) = FromPath.as_deref().and_then(crate::archive_view::split_inside) {
				let Inner = Inner.to_string_lossy().replace('\\', "/");
				crate::archive_view::rename_inside(Cx, Archive, Inner, NewName.clone());
				self.set_reselect(NewName);
				Cx.notify();
				return true;
			}
		}
		if !NewName.is_empty() && NewName != Old && self.parent_of(Ei).is_some_and(|D| crate::status_center::still_arriving(&D.join(&Old))) {
			let Msg = format!("{Old}\n\n{}", crate::t!("Bu öğe hâlâ kopyalanıyor. Kopyalama bitince yeniden adlandırın."));
			crate::prompt::notice(crate::t!("Yeniden adlandır").to_string(), Msg, Window, Cx);
			Cx.notify();
			return false;
		}
		let mut Quiet = true;
		if !NewName.is_empty() && NewName != Old {
			if let Some(Dir) = self.parent_of(Ei).map(|D| D.to_path_buf()) {
				let From = Dir.join(&Old);
				let To = Dir.join(&NewName);
				self.set_reselect_renamed(NewName.clone());
				self.show_renamed(&Old, &NewName);
				let ConfirmRx = confirm_extension_change(&Old, &NewName, self.entry(Ei).is_dir(), Window, Cx);
				Quiet = ConfirmRx.is_none();
				let Handle = Window.window_handle();
				let (F2, N2) = (From.clone(), NewName.clone());
				Cx.spawn(async move |This, Cx| {
					if let Some(r) = ConfirmRx {
						if !r.await.unwrap_or(false) {
							let _ = This.update(Cx, |v, Cx| v.rename_failed(Cx));
							return;
						}
					}
					let (Src, Dst) = (F2.clone(), F2.with_file_name(&N2));
					let Clash = Cx
						.background_spawn(async move {
							let CaseOnly = Src.to_string_lossy().to_lowercase() == Dst.to_string_lossy().to_lowercase();
							!CaseOnly && std::fs::symlink_metadata(&Dst).is_ok()
						})
						.await;
					if Clash {
						let Msg = format!("{}\n\n{}", N2, crate::t!("Bu adda bir öğe zaten var. Başka bir ad deneyin."));
						let _ = Handle.update(Cx, |_, Window, Cx| crate::prompt::notice(crate::t!("Yeniden adlandır"), Msg, Window, Cx));
						let _ = This.update(Cx, |v, Cx| v.rename_failed(Cx));
						return;
					}
					let _ = Cx.update(|Cx| crate::workspace::release_paths(std::slice::from_ref(&F2), Cx));
					let Ftp = fw_win::ftp::is_remote(&F2);
					let Result = loop {
						let (Tx, Rx) = oneshot::channel::<anyhow::Result<bool>>();
						let (F3, N3) = (F2.clone(), N2.clone());
						bg("rename", move || {
							let r = if Ftp { fw_win::remote::rename(&F3.to_string_lossy(), &N3).map(|()| true).map_err(Into::into) } else { fileops::rename(&F3, &N3) };
							let _ = Tx.send(r);
							Ok(true)
						});
						let r = Rx.await;
						if matches!(&r, Ok(Err(E)) if E.is::<fileops::InUse>())
							&& settle_in_use(vec![F2.clone()], crate::t!("Başka bir programda açık olduğu için yeniden adlandırılamıyor."), false, Handle, Cx).await
						{
							continue;
						}
						break r;
					};
					match Result {
						Ok(Ok(true)) if Ftp => {
							let _ = This.update(Cx, |v, Cx| v.refresh(Cx));
						}
						Ok(Ok(true)) => {
							crate::undo::push(crate::undo::UndoOp::Renamed { from: From.clone(), to: To.clone() });
							let _ = Cx.update(|Cx| {
								crate::tags::update(Cx, |t| t.moved(&From, &To));
								crate::places::pins_follow(Cx, &From, Some(&To));
							});
						}
						Other => {
							if let Ok(Err(E)) = Other {
								log::warn!("rename: {E:#}");
							}
							let _ = This.update(Cx, |v, Cx| v.rename_failed(Cx));
						}
					}
				})
				.detach();
			}
		}
		Cx.notify();
		Quiet

	}

	pub(crate) fn menu_dir(&self, Items: &[PathBuf]) -> Option<PathBuf> {
		self.current_dir().or_else(|| Items.first().and_then(|p| p.parent()).map(|p| p.to_path_buf()))
	}

	pub fn show_native_menu(&mut self, Background: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Items = if Background { Vec::new() } else { self.selection_paths() };
		let Some(Dir) = self.menu_dir(&Items) else { return };
		let Background = Background || Items.is_empty();
		let SingleDir = Items.len() == 1 && self.selected_is_single_dir();
		let TagViewId = if let fw_core::Location::Tag(Id) = self.location().clone() {
			Some(Id)
		} else {
			None
		};
		let Item = |Id: u32, Label: &str| ExtraItem { id: Id, label: Label.to_string(), enabled: true };
		let Extra: Vec<ExtraItem> = if Background {
			vec![
				Item(MENU_REFRESH, t!("Yenile\tCtrl+R")),
				Item(MENU_NEW_FOLDER, t!("Yeni klasör\tCtrl+Shift+N")),
				Item(MENU_NEW_TEXT, t!("Yeni metin belgesi")),
				ExtraItem { id: MENU_PASTE, label: t!("Yapıştır\tCtrl+V").into(), enabled: cloud_clipboard() || fw_win::clipboard::can_paste() },
				Item(MENU_TERMINAL, crate::ctx_menu::terminal_labels().0),
				Item(MENU_TERMINAL_ADMIN, crate::ctx_menu::terminal_labels().1),
				Item(MENU_COPY_PATH, t!("Yolu kopyala")),
				Item(MENU_COPY_NAME, t!("Adı kopyala")),
			]
		} else {
			let mut v = Vec::new();
			if self.is_search() && Items.len() == 1 {
				v.push(Item(MENU_OPEN_LOCATION, t!("Dosya konumunu aç")));
			}
			if SingleDir {
				v.push(Item(MENU_NEW_TAB, t!("Yeni sekmede aç")));
				v.push(Item(MENU_PIN, t!("Kenar çubuğuna sabitle")));
				v.push(Item(MENU_TERMINAL, crate::ctx_menu::terminal_labels().0));
				v.push(Item(MENU_TERMINAL_ADMIN, crate::ctx_menu::terminal_labels().1));
			}
			v.push(Item(MENU_COPY_PATH, t!("Yolu kopyala\tCtrl+Shift+C")));
			v.push(Item(MENU_COPY_NAME, t!("Adı kopyala")));
			if !SingleDir {
				v.push(Item(MENU_COPY_STEM, t!("Adı uzantısız kopyala")));
			}
			if !self.is_search() && crate::bulk_rename::can_bulk_rename(&Items) {
				v.push(Item(MENU_BULK_RENAME, t!("Toplu yeniden adlandır…\tF2")));
			}
			if !Items.is_empty() && Items.iter().all(|p| fw_archive::is_supported(p)) {
				v.push(Item(MENU_EXTRACT_HERE, t!("Buraya çıkar")));
				v.push(Item(MENU_EXTRACT_SMART, t!("Akıllı çıkar")));
				if Items.len() == 1 {
					v.push(Item(MENU_EXTRACT_TO, &format!("{} {}{}", t!("Klasöre çıkar:"), archive_stem(&Items[0]), std::path::MAIN_SEPARATOR)));
				} else {
					v.push(Item(MENU_EXTRACT_TO, t!("Her birini kendi klasörüne çıkar")));
				}
				v.push(Item(MENU_EXTRACT_PICK, t!("Şuraya çıkar…")));
			}
			if Items.len() == 1
				&& Items[0].extension().is_some_and(|E| E.eq_ignore_ascii_case("torrent"))
				&& Items[0].is_file()
				&& crate::addons::installed(crate::hyperdownload::ID).is_some()
			{
				v.push(Item(24u32, t!("hyperdownload ile indir")));
			}
			v.push(Item(MENU_ZIP, t!("ZIP olarak sıkıştır")));
			v.push(Item(MENU_7Z, t!("7z olarak sıkıştır")));
			v.push(Item(MENU_TAGS, t!("Etiketle…")));
			if TagViewId.is_some() {
				v.push(Item(28u32, t!("Etiketi kaldır")));
			} else if Cx.global::<crate::tags::Tags>().0.any_tagged(&Items) {
				v.push(Item(MENU_CLEAR_TAGS, t!("Tüm etiketleri kaldır")));
			}
			v.push(Item(MENU_SHELF, t!("Rafa ekle\tCtrl+Shift+S")));
			if crate::ferry::running(Cx) && !Items.iter().any(|p| crate::archive_view::split(p).is_some() && !p.exists()) {
				v.push(Item(25u32, t!("Ferry ile gönder")));
			}
			if self.dual {
				if SingleDir {
					v.push(Item(MENU_OTHER_OPEN, t!("Diğer panelde aç")));
				}
				v.push(Item(MENU_OTHER_COPY, t!("Diğer panele kopyala")));
				v.push(Item(MENU_OTHER_MOVE, t!("Diğer panele taşı")));
			}
			v
		};
		let TargetDir = if SingleDir { Items[0].clone() } else { Dir.clone() };
		let mut Extra = Extra;
		let Mp = Cx.global::<crate::settings::Settings>().menu.clone();
		Extra.retain(|I| classic_extra_shown(I.id, Background, &Mp));
		if !crate::ctx_menu::can_open_terminal(&TargetDir) {
			Extra.retain(|I| I.id != MENU_TERMINAL && I.id != MENU_TERMINAL_ADMIN);
		}
		let TagItems = Items.clone();
		let PasteDirUi = Dir.clone();
		let (Tx, Rx) = oneshot::channel::<(MenuOutcome, Option<(Vec<PathBuf>, Transfer)>, Option<fw_core::touched::Touched>)>();
		let ShellDir = Dir.clone();
		self.native_menu = true;
		Cx.notify();
		#[cfg(windows)]
		let Extended = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
		#[cfg(not(windows))]
		let Extended = false;
		fw_win::sta::run(move |Owner| {
			#[cfg(windows)]
			let Pos = {
				let mut Pt = POINT::default();
				unsafe {
					let _ = GetCursorPos(&mut Pt);
				}
				(Pt.x, Pt.y)
			};
			#[cfg(not(windows))]
			let Pos = (0, 0);
			let r = if Background {
				fw_win::ctxmenu::show_for_background(Owner, &Dir, Pos, Extended, &Extra)
			} else {
				fw_win::ctxmenu::show_for_items(Owner, &Items, Pos, Extended, &Extra)
			};
			let r = r.unwrap_or_else(|E| {
				log::warn!("context menu: {E:#}");
				MenuOutcome::Dismissed
			});
			let Clip = if r == MenuOutcome::Custom(MENU_PASTE) {
				cloud_paste().or_else(|| fw_win::clipboard::get_files(Owner).ok().flatten())
			} else {
				None
			};
			let Touched = matches!(r, MenuOutcome::Invoked(_) | MenuOutcome::NewFile(_)).then(|| crate::status_center::within(&[ShellDir]));
			let _ = Tx.send((r, Clip, Touched));
		});
		let Handle = Window.window_handle();
		Cx.spawn(async move |This, Cx| {
			let (Outcome, Clip, Touched) = Rx.await.unwrap_or((MenuOutcome::Dismissed, None, None));
			if let Some(t) = &Touched {
				Cx.update(|Cx| crate::workspace::reread_touched(t, Cx));
			}
			let _ = This.update(Cx, |v, Cx| {
				v.native_menu = false;
				Cx.notify();
			});
			if classic_outcome_opens_rename(&Outcome) {
				let _ = Handle.update(Cx, |_, Window, _| {
					if !Window.is_window_active() {
						Window.activate_window();
					}
				});
			}
			let _ = This.update(Cx, |v, Cx| match Outcome {
				MenuOutcome::Custom(MENU_PASTE) => {
					if let Some((Paths, kind)) = Clip {
						crate::status_center::transfer_paste(Cx, Handle, kind, Paths, PasteDirUi.clone(), |_, _| {});
					} else if fw_win::vfiles::clipboard_has() {
						crate::status_center::paste_virtual_with_owner(Cx, Some(Handle), PasteDirUi.clone(), |_, _| {});
					}
				}
				MenuOutcome::Rename => {
					v.request_rename();
					Cx.notify();
				}
				MenuOutcome::OpenLocation(Target) => v.show_location(&Target, Cx),
				MenuOutcome::Custom(MENU_REFRESH) => v.refresh(Cx),
				MenuOutcome::Custom(MENU_NEW_FOLDER) | MenuOutcome::NewFolder => v.create_new_here(true, Cx),
				MenuOutcome::Custom(MENU_NEW_TEXT) => v.create_new_here(false, Cx),
				MenuOutcome::NewFile(path) => {
					let OpenRename = crate::settings::starts_rename_after_create(Cx.global::<crate::settings::Settings>());
					v.expect_new_item(path.file_name().map(|n| n.to_string_lossy().into_owned()), OpenRename, Cx);
				}
				MenuOutcome::Custom(MENU_COPY_PATH) => v.copy_path(Cx),
				MenuOutcome::Custom(MENU_COPY_NAME) if Background => copy_folder_name(&PasteDirUi, Cx),
				MenuOutcome::Custom(MENU_COPY_NAME) => v.copy_names(false, Cx),
				MenuOutcome::Custom(MENU_COPY_STEM) => v.copy_names(true, Cx),
				MenuOutcome::Custom(MENU_TERMINAL) => crate::ctx_menu::open_terminal(TargetDir.clone()),
				MenuOutcome::Custom(MENU_TERMINAL_ADMIN) => crate::ctx_menu::open_terminal_admin(TargetDir.clone()),
				MenuOutcome::Custom(MENU_NEW_TAB) => {
					Cx.emit(crate::folder_view::FolderEvent::OpenInNewTab(fw_core::Location::Path(TargetDir.clone())))
				}
				MenuOutcome::Custom(MENU_PIN) => v.pin(TargetDir.clone(), Cx),
				MenuOutcome::Custom(Id @ (MENU_EXTRACT_HERE | MENU_EXTRACT_TO | MENU_EXTRACT_SMART)) => {
					use crate::status_center::ExtractTo;
					let To = match Id {
						MENU_EXTRACT_HERE => ExtractTo::Here,
						MENU_EXTRACT_TO => ExtractTo::Named,
						_ => ExtractTo::Smart,
					};
					crate::status_center::extract_to(Cx, TagItems.clone(), To);
				}
				MenuOutcome::Custom(MENU_EXTRACT_PICK) => crate::status_center::extract_pick(Cx, TagItems.clone()),
				MenuOutcome::Custom(24u32) => {
					if let Some(File) = TagItems.first() {
						let Dir = File.parent().map(|D| D.to_path_buf()).unwrap_or_default();
						crate::hyperdownload::download_torrent(File.clone(), Dir, Cx)
					}
				}
				MenuOutcome::Custom(Id @ (MENU_ZIP | MENU_7Z)) => {
					let Format = if Id == MENU_ZIP { fw_archive::Format::Zip } else { fw_archive::Format::SevenZ };
					if let Some(First) = TagItems.first() {
						let Dir = First.parent().map(|p| p.to_path_buf()).unwrap_or_default();
						let Stem = if TagItems.len() == 1 {
							First.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| t!("Arşiv").into())
						} else if Dir.file_name().is_none() {
							t!("Arşiv").into()
						} else {
							fw_core::history::display_name(&Dir)
						};
						let Dest = Dir.join(format!("{Stem}.{}", Format.extension()));
						crate::status_center::compress(Cx, TagItems.clone(), Dest, Format);
					}
				}
				MenuOutcome::Custom(MENU_TAGS) => v.tag_menu(TagItems.clone(), Cx),
				MenuOutcome::Custom(28u32) => {
					if let Some(Id) = TagViewId {
						crate::tags::update(Cx, |t| {
							let On: Vec<PathBuf> =
								TagItems.iter().filter(|p| t.has(p, Id)).cloned().collect();
							t.toggle(&On, Id);
						});
					}
				}
				MenuOutcome::Custom(MENU_CLEAR_TAGS) => {
					crate::tags::update(Cx, |t| t.clear(&TagItems));
					Cx.notify();
				}
				MenuOutcome::Custom(25u32) => v.ferry_menu(TagItems.clone(), Cx),
				MenuOutcome::Custom(MENU_SHELF) => Cx.emit(crate::folder_view::FolderEvent::AddToShelf(TagItems.clone())),
				MenuOutcome::Custom(MENU_OTHER_OPEN) => {
					Cx.emit(crate::folder_view::FolderEvent::OpenInOtherPane(fw_core::Location::Path(TargetDir.clone())))
				}
				MenuOutcome::Custom(Id @ (MENU_OTHER_COPY | MENU_OTHER_MOVE)) => {
					let kind = if Id == MENU_OTHER_COPY { Transfer::Copy } else { Transfer::Move };
					Cx.emit(crate::folder_view::FolderEvent::ToOtherPane(kind, TagItems.clone()))
				}
				MenuOutcome::Custom(MENU_BULK_RENAME) => Cx.emit(crate::folder_view::FolderEvent::BulkRename(TagItems.clone())),
				MenuOutcome::Custom(MENU_OPEN_LOCATION) => {
					if let Some(p) = TagItems.first() {
						if let (Some(Parent), Some(Name)) = (p.parent(), p.file_name()) {
							v.set_reselect(Name.to_string_lossy().into_owned());
							v.navigate(fw_core::Location::Path(Parent.to_path_buf()), Cx);
						}
					}
				}
				_ => {}
			});
		})
		.detach();

	}

	#[cfg(windows)]
	pub(crate) fn open_cloud_files(&self, Items: &[u32], Cx: &mut Context<Self>) {

		let Some((Generation, folder)) = self.cloud_target() else { return };
		let Files: Vec<_> = Items.iter().filter_map(|&I| {
			let entry = self.entries.get(I as usize).filter(|E| !E.is_dir())?;
			folder.child(&entry.name)
		}).collect();
		if Files.is_empty() { return; }
		let Sort = self.sort;
		let View = Cx.entity().downgrade();
		crate::hyperdrive::transfer::temp::tracked(Generation, Files, Cx, move |Result, Cx| {
			let Some(mut Copies) = Result else { return };
			let Some(View) = View.upgrade() else { return };
			if View.read(Cx).cloud_target() != Some((Generation, folder)) { return; }
			std::thread::spawn(move || {
				if crate::hyperdrive::transfer::generation() != Some(Generation) { return; }
				Copies.retain();
				if Copies.paths.len() == 1 {
					if fw_win::openrules::open_in_order(&Copies.paths[0], Sort.key, Sort.dir == fw_core::SortDir::Asc).is_err() {
						log::warn!("hyperdrive: could not open the downloaded file");
					}
				} else {
					fw_win::openrules::open_many(std::mem::take(&mut Copies.paths), Sort);
				}
			});
		});

	}

	#[cfg(windows)]
	fn drag_cloud_files(&self, Grabbed: u32, Window: &mut Window, Cx: &mut Context<Self>) {

		use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
		let Some((Generation, folder)) = self.cloud_target() else { return };
		let Some(Button) = fw_win::dnd::held_drag_button() else { return };
		let Items = self.cloud_selection();
		if Items.iter().any(|(_, Dir)| *Dir) {
			crate::prompt::notice(t!("hyperdrive dosya aktarımı"), t!("Klasörleri aktarmak için Kopyala ve Yapıştır komutlarını kullanın.").to_string(), Window, Cx);
			return;
		}
		let Some(entry) = self.entries.get(Grabbed as usize) else { return };
		let Some(First) = folder.child(&entry.name) else { return };
		let Files: Vec<_> = Items.into_iter().filter_map(|(Name, _)| folder.child(&Name)).collect();
		if !Files.contains(&First) { return; }
		let Files = from_grabbed(Files, Some(&First));
		let UiThread = unsafe {
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
			windows::Win32::System::Threading::GetCurrentThreadId()
		};
		let Finished = Arc::new(AtomicBool::new(false));
		let Done = Finished.clone();
		let Cancel = crate::hyperdrive::transfer::temp::tracked(Generation, Files, Cx, move |Result, _| {
			Done.store(true, Ordering::Relaxed);
			let Some(mut Copies) = Result else { return };
			std::thread::spawn(move || fw_win::sta::run_drag(move |Owner| {
				if crate::hyperdrive::transfer::generation() != Some(Generation) || !fw_win::dnd::drag_button_down(Button) { return; }
				match fw_win::dnd::drag_downloads(Owner, UiThread, &Copies.paths, Button) {
					Ok(Effect) if Effect.0 != 0 => Copies.retain(),
					Ok(_) => {}
					Err(_) => log::warn!("hyperdrive: could not drag downloaded files"),
				}
			}));
		});
		if let Some(Cancel) = Cancel {
			Cx.spawn(async move |_, Cx| {
				while !Finished.load(Ordering::Relaxed) && !Cancel.load(Ordering::Relaxed) {
					if !fw_win::dnd::drag_button_down(Button) {
						Cancel.store(true, Ordering::Relaxed);
						break;
					}
					Cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
				}
			}).detach();
		}

	}

	pub fn start_drag_out(&mut self, Grabbed: u32, _window: &mut Window, _cx: &mut Context<Self>) {

		#[cfg(windows)]
		if self.location().cloud_address().is_some() {
			return self.drag_cloud_files(Grabbed, _window, _cx);
		}
		let Items = from_grabbed(self.selection_paths(), self.path_of(Grabbed).as_ref());
		if Items.iter().any(|p| crate::archive_view::split(p).is_some() && !p.exists()) {
			let Bytes: u64 = self.selected.iter().filter_map(|&I| self.entries.get(I as usize)).map(|E| E.size).sum();
			if Bytes <= DRAG_EXTRACT_MAX {
				drag_archive_items_out(Items);
			} else {
				drag_large_archive_items_out(Items);
			}
			return;
		}
		if Items.first().is_some_and(|p| fw_win::ftp::is_remote(p)) {
			let Bytes: u64 = self.selected.iter().filter_map(|&I| self.entries.get(I as usize)).map(|E| E.size).sum();
			if Bytes <= DRAG_EXTRACT_MAX {
				drag_ftp_items_out(self.ftp_items(&Items));
				return;
			}
		}
		drag_paths_out(Items);

	}
}

pub(crate) fn from_grabbed<T: PartialEq>(mut Items: Vec<T>, Grabbed: Option<&T>) -> Vec<T> {

	if let Some(At) = Grabbed.and_then(|G| Items.iter().position(|I| I == G)) {
		Items.rotate_left(At);
	}
	Items

}

fn drag_ftp_items_out(Items: Vec<(String, bool)>) {

	#[cfg(windows)]
	let UiThread = unsafe {
		let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
		let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
		Tid
	};
	#[cfg(not(windows))]
	let UiThread = 0u32;
	std::thread::spawn(move || {
		let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
		let Dest = crate::archive_view::temp_root().join(format!("ftp-{Stamp:x}"));
		let Real: std::io::Result<Vec<PathBuf>> = std::fs::create_dir_all(&Dest).and_then(|()| {
			Items
				.iter()
				.filter_map(|(Url, IsDir)| match fw_win::remote::download_into(Url, *IsDir, &Dest) {
					Err(E) if matches!(E.kind(), std::io::ErrorKind::InvalidInput | std::io::ErrorKind::AlreadyExists) => {
						log::info!("drag: left out: {E}");
						None
					}
					r => Some(r),
				})
				.collect()
		});
		let Real = match Real {
			Ok(r) => r,
			Err(E) => {
				log::warn!("drag: could not download from the server: {E}");
				return;
			}
		};
		fw_win::sta::run_drag(move |Owner| {
			if let Err(E) = fw_win::dnd::drag_out_copy_only(Owner, UiThread, &Real) {
				log::warn!("drag: {E:#}");
			}
		});
	});

}

const DRAG_EXTRACT_MAX: u64 = 256 << 20;

type Pasted = fw_win::clipboard::Content;

fn pasted_stem(What: &str, Now: chrono::NaiveDateTime) -> String {
	format!("{What} {}", Now.format("%Y-%m-%d %H%M%S"))
}

fn encode_pasted_image(Img: &image::RgbaImage, Format: crate::settings::PasteImageFormat) -> anyhow::Result<Vec<u8>> {

	let mut Bytes = Vec::new();
	match Format {
		crate::settings::PasteImageFormat::Png => Img.write_to(&mut std::io::Cursor::new(&mut Bytes), image::ImageFormat::Png)?,
		crate::settings::PasteImageFormat::Jpeg => {
			let mut Flat = image::DynamicImage::ImageRgba8(Img.clone()).to_rgb8();
			for (p, Src) in Flat.pixels_mut().zip(Img.pixels()) {
				for c in 0..3 {
					let A = u16::from(Src.0[3]);
					p.0[c] = ((u16::from(Src.0[c]) * A + 255 * (255 - A)) / 255) as u8;
				}
			}
			Flat.write_to(&mut std::io::Cursor::new(&mut Bytes), image::ImageFormat::Jpeg)?
		}
		crate::settings::PasteImageFormat::Webp => Img.write_to(&mut std::io::Cursor::new(&mut Bytes), image::ImageFormat::WebP)?,
	}
	Ok(Bytes)

}

fn paste_as_file(What: Pasted, Dir: PathBuf, View: WeakEntity<FolderView>, Cx: &mut App) {

	let Task = write_pasted(What, Dir, Cx);
	Cx.spawn(async move |Cx| match Task.await {
		Ok(path) => {
			crate::undo::push(crate::undo::UndoOp::Created { path: path.clone() });
			let Name = path.file_name().map(|n| n.to_string_lossy().into_owned());
			let _ = View.update(Cx, |v, Cx| v.expect_new_item(Name, true, Cx));
		}
		Err(E) => log::warn!("paste as a file: {E:#}"),
	})
	.detach();

}

pub(crate) fn write_pasted(What: Pasted, Dir: PathBuf, Cx: &App) -> Task<anyhow::Result<PathBuf>> {

	let Format = Cx.global::<crate::settings::Settings>().paste_image_format;
	Cx.background_spawn(async move {
		let (Label, Ext, Bytes) = match What {
			Pasted::Text(t) => (t!("Yapıştırılan metin"), ".txt", t.into_bytes()),
			Pasted::Png(Png) if Format == crate::settings::PasteImageFormat::Png => (t!("Yapıştırılan resim"), ".png", Png),
			Pasted::Png(Png) => {
				let Img = image::load_from_memory(&Png)?.into_rgba8();
				(t!("Yapıştırılan resim"), Format.ext(), encode_pasted_image(&Img, Format)?)
			}
			Pasted::Rgba { w: W, h, rgba: Rgba } => {
				let Img = image::RgbaImage::from_raw(W, h, Rgba).ok_or_else(|| anyhow::anyhow!("picture size"))?;
				(t!("Yapıştırılan resim"), Format.ext(), encode_pasted_image(&Img, Format)?)
			}
		};
		let Stem = pasted_stem(Label, chrono::Local::now().naive_local());
		let path = fileops::unique_name(&Dir, &Stem, Ext);
		std::fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut F| std::io::Write::write_all(&mut F, &Bytes))?;
		anyhow::Ok(path)
	})

}

pub(crate) fn drag_archive_items_out(Items: Vec<PathBuf>) {

	#[cfg(windows)]
	let UiThread = unsafe {
		let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
		let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
		Tid
	};
	#[cfg(not(windows))]
	let UiThread = 0u32;
	fw_win::dnd::drag_asked();
	let Cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
	let (Members, Stop) = (Items.clone(), Cancel.clone());
	let Handle = std::thread::spawn(move || {
		let Copies = crate::archive_view::extract_items(&Items, &|| Stop.load(std::sync::atomic::Ordering::Relaxed), &mut |_| {});
		if let Ok(c) = &Copies {
			crate::archive_view::note_dragged(&Items, c);
		}
		Copies
	});
	fw_win::sta::run_drag(move |Owner| {
		if let Err(E) = fw_win::dnd::drag_out_deferred(Owner, UiThread, Members, Handle, Cancel) {
			log::warn!("drag: {E:#}");
		}
	});

}

fn drag_large_archive_items_out(Items: Vec<PathBuf>) {

	#[cfg(windows)]
	let UiThread = unsafe {
		let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
		let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
		Tid
	};
	#[cfg(not(windows))]
	let UiThread = 0u32;
	fw_win::dnd::drag_asked();
	fw_win::sta::run_drag(move |Owner| {
		if let Err(E) = fw_win::dnd::drag_out_large(Owner, UiThread, Items) {
			log::warn!("drag: {E:#}");
		}
	});

}

pub(crate) fn drag_paths_out(Items: Vec<PathBuf>) {
	{
		if Items.is_empty() {
			return;
		}
		#[cfg(windows)]
		let UiThread = unsafe {
			let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
			Tid
		};
		#[cfg(not(windows))]
		let UiThread = 0u32;
		fw_win::dnd::drag_asked();
		fw_win::sta::run_drag(move |Owner| {
			if let Err(E) = fw_win::dnd::drag_out(Owner, UiThread, &Items) {
				log::warn!("drag: {E:#}");
			}
		});
	}
}

impl FolderView {
	pub fn tag_menu(&mut self, Paths: Vec<PathBuf>, Cx: &mut Context<Self>) {

		let Store = &Cx.global::<crate::tags::Tags>().0;
		let Items: Vec<ExtraItem> = Store
			.defs
			.iter()
			.map(|D| {
				let All = Paths.iter().all(|p| Store.has(p, D.id));
				ExtraItem { id: 100u32 + D.id, label: format!("{}  {}", if All { "●" } else { "○" }, crate::i18n::td(&D.name)), enabled: true }
			})
			.collect();
		let (Tx, Rx) = oneshot::channel::<Option<u32>>();
		fw_win::sta::run(move |Owner| {
			#[cfg(windows)]
			let Pos = {
				let mut Pt = POINT::default();
				unsafe {
					let _ = GetCursorPos(&mut Pt);
				}
				(Pt.x, Pt.y)
			};
			#[cfg(not(windows))]
			let Pos = (0, 0);
			let _ = Tx.send(fw_win::ctxmenu::show_simple(Owner, Pos, &Items));
		});
		Cx.spawn(async move |This, Cx| {
			if let Ok(Some(Id)) = Rx.await {
				let _ = This.update(Cx, |_, Cx| {
					crate::tags::update(Cx, |t| t.toggle(&Paths, Id - 100u32));
					Cx.notify();
				});
			}
		})
		.detach();

	}

	pub fn ferry_menu(&mut self, Paths: Vec<PathBuf>, Cx: &mut Context<Self>) {

		let Peers = crate::ferry::peers(Cx);
		let mut Items: Vec<ExtraItem> = Peers.iter().enumerate().map(|(I, p)| ExtraItem { id: 10_000u32 + I as u32, label: p.name.clone(), enabled: true }).collect();
		if Items.is_empty() {
			Items.push(ExtraItem { id: 10_000u32 - 1, label: t!("Yakında cihaz yok").to_string(), enabled: false });
		}
		let SettingsId = 10_000u32 + Peers.len() as u32;
		Items.push(ExtraItem { id: SettingsId, label: t!("Ferry ayarları…").to_string(), enabled: true });
		let (Tx, Rx) = oneshot::channel::<Option<u32>>();
		fw_win::sta::run(move |Owner| {
			#[cfg(windows)]
			let Pos = {
				let mut Pt = POINT::default();
				unsafe {
					let _ = GetCursorPos(&mut Pt);
				}
				(Pt.x, Pt.y)
			};
			#[cfg(not(windows))]
			let Pos = (0, 0);
			let _ = Tx.send(fw_win::ctxmenu::show_simple(Owner, Pos, &Items));
		});
		Cx.spawn(async move |_, Cx| {
			if let Ok(Some(Id)) = Rx.await {
				Cx.update(|Cx| {
					if Id == SettingsId {
						crate::ferry::open_settings(Cx);
					} else if let Some(Peer) = Id.checked_sub(10_000u32).and_then(|I| Peers.get(I as usize)) {
						crate::ferry::send(Peer, Paths.clone(), Cx);
					}
				});
			}
		})
		.detach();

	}

	pub fn pin(&mut self, Dir: PathBuf, Cx: &mut Context<Self>) {

		log::debug!("pin: {}", Dir.display());
		let Current: Vec<PathBuf> = self.places_pinned_paths(Cx);
		crate::settings::update(Cx, |s| {
			let mut v = s.pinned.clone().unwrap_or(Current);
			if !v.contains(&Dir) {
				v.push(Dir);
			}
			s.pinned = Some(v);
		});
		log::debug!("pin: saved, the sidebar is read again");
		self.refresh_places(Cx);

	}

	pub fn pin_shortcut(&mut self, Link: PathBuf, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			let L = Link.clone();
			let folder = Cx.background_executor().spawn(async move { crate::folder_view::shortcut_folder(&L) }).await;
			match folder {
				Some(Dir) => {
					let _ = This.update(Cx, |This, Cx| This.pin(Dir, Cx));
				}
				None => {
					log::info!("pin: {} does not point at a folder", Link.display());
					let Text = t!("Bu kısayol bir klasörü göstermiyor: kenar çubuğuna yalnızca klasörler sabitlenebilir.").to_string();
					let _ = Cx.update(|Cx| {
						if let Some(W) = Cx.active_window() {
							let _ = W.update(Cx, |_, Window, Cx| crate::prompt::notice(t!("Kenar çubuğuna sabitle"), Text, Window, Cx));
						}
					});
				}
			}
		})
		.detach();
	}

	pub fn properties(&self, Cx: &mut App) {

		let mut Paths = self.selection_paths();
		if Paths.is_empty() {
			Paths.extend(self.current_dir());
		}
		crate::properties_view::open(Paths, self.images.clone(), Cx);

	}

	pub fn open_selection_in(&mut self, Program: String, Window: &mut Window, Cx: &mut Context<Self>) {

		let Files = self.selection_paths();
		if Files.is_empty() {
			return;
		}
		let (Tx, Rx) = oneshot::channel::<Option<String>>();
		let Started = Program.clone();
		crate::archive_view::with_real_items(Cx, Files, move |Real| {
			std::thread::spawn(move || {
				let mut Failed = None;
				for F in &Real {
					if let Err(E) = fw_win::openrules::open_in(&Started, F) {
						log::warn!("open with {Started:?}: {E:#}");
						Failed = Some(format!("{E:#}"));
						break;
					}
				}
				let _ = Tx.send(Failed);
			});
			Ok(())
		});
		Cx.spawn_in(Window, async move |_, Cx| {
			if let Ok(Some(Why)) = Rx.await {
				let _ = Cx.update(|Window, Cx| {
					crate::prompt::show(
						format!("{}: {}", t!("Program başlatılamadı"), fw_core::openrules::program_label(&Program)),
						Some(format!("{Program}\n{Why}")),
						None,
						vec![crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, |_, _, _| Ok(()))],
						Window,
						Cx,
					);
				});
			}
		})
		.detach();

	}

	pub fn open_with(&self, Cx: &mut App) {
		if let Some(p) = self.selection_paths().into_iter().next() {
			crate::archive_view::with_real_items(Cx, vec![p], move |Real| {
				if let Some(p) = Real.into_iter().next() {
					fw_win::sta::run(move |_| {
						let _ = fw_win::shell::open_with(&p);
					});
				}
				Ok(())
			});
		}
	}
}

pub(crate) fn delete_asks(TcQuestion: bool, Device: bool, Permanent: bool, Pref: crate::settings::DeletePref, BinAsks: impl FnOnce() -> bool) -> bool {

	use crate::settings::DeletePref;
	TcQuestion
		|| Device
		|| match Pref {
			DeletePref::Always => true,
			DeletePref::PermanentOnly => Permanent || BinAsks(),
			DeletePref::Never => false,
		}

}

#[cfg(test)]
mod delete_ask_tests {
	use super::delete_asks;
	use crate::settings::DeletePref;

	#[test]
	fn a_delete_asks_per_the_settings_and_always_with_total_commanders_question() {

		let No = || false;
		assert!(delete_asks(true, false, false, DeletePref::Never, No), "Total Commander's question");
		assert!(delete_asks(false, true, false, DeletePref::Never, No), "a device name goes for good: asked");
		assert!(!delete_asks(false, false, false, DeletePref::PermanentOnly, No), "to the Recycle Bin, asked only for good");
		assert!(delete_asks(false, false, false, DeletePref::PermanentOnly, || true), "... or when the bin's own question is on");
		assert!(delete_asks(false, false, true, DeletePref::PermanentOnly, No));
		assert!(delete_asks(false, false, false, DeletePref::Always, No));
		assert!(!delete_asks(false, false, true, DeletePref::Never, || true));

	}
}

#[cfg(test)]
mod tests {
	#[cfg(windows)]
	#[test]
	fn flattening_does_not_go_through_a_junction() {

		let Base = std::env::temp_dir().join(format!("fw-flatten-link-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let (Dir, Away) = (Base.join("dir"), Base.join("away"));
		std::fs::create_dir_all(Dir.join("sub")).unwrap();
		std::fs::create_dir_all(&Away).unwrap();
		std::fs::write(Away.join("mine.txt"), b"x").unwrap();
		std::fs::write(Dir.join("sub").join("a.txt"), b"a").unwrap();
		let Link = Dir.join("sub").join("link");
		let Made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&Link).arg(&Away).output().is_ok_and(|O| O.status.success());
		assert!(Made, "mklink /J");
		let mut Rec = super::Flattened::default();
		assert!(super::flatten(&Dir, &fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Default::default()), &mut Rec).unwrap());
		assert!(Away.join("mine.txt").is_file(), "the file behind the junction stays");
		assert!(Dir.join("a.txt").is_file() && !Dir.join("mine.txt").exists());
		let _ = std::fs::remove_dir(Dir.join("link"));
		let _ = std::fs::remove_dir_all(&Base);

	}

	use std::path::PathBuf;

	#[test]
	fn the_programs_holding_a_file_are_one_row_each() {

		let L = |Pid: u32, Name: &str| fw_win::lockers::Locker { pid: Pid, name: Name.into() };
		let Rows = super::holder_rows(&[L(1, "Brave Browser"), L(2, "Brave Browser"), L(3, "Word"), L(4, "Brave Browser"), L(5, "")]);
		assert_eq!(Rows.len(), 3, "Brave once, Word once, the unnamed one once");
		assert_eq!(Rows[0].0, "Brave Browser");
		assert!(Rows[0].1.contains('3'), "the count of its processes: {:?}", Rows[0].1);
		assert_eq!(Rows[1], ("Word".to_string(), "PID 3".to_string()));
		assert_eq!(Rows[2], ("PID 5".to_string(), "PID 5".to_string()));

	}

	#[test]
	fn a_held_file_is_shown_relative_to_the_folder() {

		let Root = PathBuf::from(r"C:\Users\Public\Demo\Project");
		let Targets = vec![Root.clone()];
		assert_eq!(super::blocking_display_path(&Targets, &Root.join("logs").join("latest.log")), r"logs\latest.log");
		assert_eq!(super::blocking_display_path(&Targets, &Root.join("docs").join("notes.docx")), r"docs\notes.docx");
		let Other = PathBuf::from(r"C:\Users\Public\Demo\Other");
		let Both = vec![Root.clone(), Other.clone()];
		assert_eq!(super::blocking_display_path(&Both, &Root.join("logs").join("latest.log")), r"Project\logs\latest.log");
		assert_eq!(super::blocking_display_path(&Both, &Other.join("a.txt")), r"Other\a.txt");
		assert_eq!(super::blocking_display_path(&Targets, &PathBuf::from(r"C:\Elsewhere\free.txt")), "free.txt");
		let Single = vec![Root.join("logs").join("latest.log")];
		assert_eq!(super::blocking_display_path(&Single, &Single[0]), "latest.log");

	}

	#[test]
	fn the_in_use_dialog_lists_each_file_with_its_program() {

		use fw_win::lockers::{HeldFile, Holdings, Locker};
		let Root = PathBuf::from(r"C:\Users\Public\Demo\Project");
		let L = |Pid, Name: &str| Locker { pid: Pid, name: Name.into() };
		let Holdings = Holdings {
			files: vec![
				HeldFile { path: Root.join("logs").join("latest.log"), lockers: vec![L(14280, "java.exe"), L(14281, "java.exe")] },
				HeldFile { path: Root.join("docs").join("notes.docx"), lockers: vec![L(8932, "Microsoft Word")] },
			],
			folder_lockers: vec![L(77, "explorer.exe")],
			partial: true,
		};
		let Rich = super::in_use_rich(std::slice::from_ref(&Root), &Holdings);
		let (Heading, Rows) = Rich.list.expect("a list");
		assert_eq!(Heading.as_ref(), crate::t!("Kullanımdaki dosyalar ve programlar"));
		assert_eq!(Rows.len(), 3);
		assert_eq!(Rows[0].1.as_ref(), r"logs\latest.log");
		assert_eq!(Rows[0].2.as_ref(), "java.exe (PID 14280), java.exe (PID 14281)");
		assert_eq!(Rows[1].1.as_ref(), r"docs\notes.docx");
		assert_eq!(Rows[1].2.as_ref(), "Microsoft Word (PID 8932)");
		assert_eq!(Rows[2].1.as_ref(), "explorer.exe");
		assert_eq!(Rows[2].2.as_ref(), "PID 77");
		let Msg = super::in_use_message("It can't be deleted.", &Holdings, false);
		assert!(Msg.starts_with("It can't be deleted."));
		assert!(Msg.contains(crate::t!("Windows bazı programlar için yalnızca klasörü bildiriyor; bu programların hangi dosyayı açtığı belirlenemedi.")), "{Msg}");
		assert!(Msg.contains(crate::t!("Klasör taraması sınırlıydı; sonuçlar eksik olabilir.")), "{Msg}");

	}

	#[test]
	fn a_folder_level_holder_keeps_the_program_rows_and_says_the_item_is_unknown() {

		use fw_win::lockers::{HeldFile, Holdings, Locker};
		let Root = PathBuf::from(r"C:\Users\Public\Demo\Project");
		let Holdings = Holdings { files: Vec::new(), folder_lockers: vec![Locker { pid: 12, name: "powershell.exe".into() }], partial: false };
		let Rich = super::in_use_rich(std::slice::from_ref(&Root), &Holdings);
		let (Heading, Rows) = Rich.list.expect("a list");
		assert_eq!(Heading.as_ref(), crate::t!("Kullanan programlar"));
		assert_eq!(Rows.len(), 1);
		assert_eq!(Rows[0].1.as_ref(), "powershell.exe");
		assert_eq!(Rows[0].2.as_ref(), "PID 12");
		let Msg = super::in_use_message("It can't be deleted.", &Holdings, false);
		assert!(Msg.contains(crate::t!("Windows yalnızca klasörün kullanımda olduğunu bildiriyor; tam olarak hangi öğenin engellediği belirlenemedi.")), "{Msg}");
		let Partial = Holdings { partial: true, ..Holdings::default() };
		let Msg = super::in_use_message("It can't be deleted.", &Partial, false);
		assert!(Msg.contains(crate::t!("Klasör taraması sınırlıydı; sonuçlar eksik olabilir.")), "{Msg}");
		assert!(Msg.contains(crate::t!("Onu kullanan programı ya da pencereyi kapatıp yeniden deneyin.")), "{Msg}");
		let File = Root.join("logs").join("latest.log");
		let One = Holdings { files: vec![HeldFile { path: File.clone(), lockers: vec![Locker { pid: 12, name: "notepad.exe".into() }] }], ..Holdings::default() };
		let Rich = super::in_use_rich(std::slice::from_ref(&File), &One);
		let (Heading, Rows) = Rich.list.expect("a list");
		assert_eq!(Heading.as_ref(), crate::t!("Kullanan programlar"));
		assert_eq!(Rows[0].1.as_ref(), "notepad.exe");
		let Msg = super::in_use_message("It can't be renamed.", &One, true);
		assert_eq!(Msg, "It can't be renamed.");

	}

	use super::{Flattened, fileops, flatten, pasted_stem, reflatten, unflatten};

	#[test]
	fn copied_names_keep_selection_order_and_omit_the_parent_paths() {

		let Items = [("a/研究計畫 v2.pdf".into(), false), ("b/notes.tar.gz".into(), false), ("c/notes.tar.gz".into(), false)];
		assert_eq!(super::clipboard_names(&Items, false), "研究計畫 v2.pdf\r\nnotes.tar.gz\r\nnotes.tar.gz");
		assert_eq!(super::clipboard_names(&Items, true), "研究計畫 v2\r\nnotes.tar\r\nnotes.tar");

	}

	#[test]
	fn only_file_extensions_are_removed_inside_an_archive() {

		let Items = [("a.zip/v1.2/".into(), true), ("a.zip/v1.2/.env".into(), false), ("a.zip/v1.2/README".into(), false), ("a.zip/v1.2/a.txt".into(), false)];
		assert_eq!(super::clipboard_names(&Items, true), "v1.2\r\n.env\r\nREADME\r\na");

	}

	#[test]
	fn a_drive_or_share_has_a_name_without_a_trailing_separator() {

		let Items = [(r"C:\".into(), true), (r"\\server\photos.2026\".into(), true), (r"\\?\D:\".into(), true)];
		assert_eq!(super::clipboard_names(&Items, true), "C:\r\nphotos.2026\r\nD:");

	}

	#[test]
	fn a_pasted_file_is_named_by_the_time_and_a_clash_gets_a_number() {

		let At = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap().and_hms_opt(14, 30, 5).unwrap();
		let Stem = pasted_stem("Pasted image", At);
		assert_eq!(Stem, "Pasted image 2026-12-08 143005");
		let Dir = std::env::temp_dir().join(format!("fw_pasted_name_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let First = fileops::unique_name(&Dir, &Stem, ".png");
		assert_eq!(First.file_name().unwrap().to_string_lossy(), "Pasted image 2026-12-08 143005.png");
		std::fs::write(&First, b"x").unwrap();
		let Second = fileops::unique_name(&Dir, &Stem, ".png");
		assert_eq!(Second.file_name().unwrap().to_string_lossy(), "Pasted image 2026-12-08 143005 (2).png");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn pasted_picture_is_encoded_in_the_format_settings_names() {

		let Img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
		let Png = super::encode_pasted_image(&Img, crate::settings::PasteImageFormat::Png).unwrap();
		assert_eq!(&Png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
		let Jpg = super::encode_pasted_image(&Img, crate::settings::PasteImageFormat::Jpeg).unwrap();
		assert_eq!(&Jpg[..2], &[0xFF, 0xD8]);
		let Webp = super::encode_pasted_image(&Img, crate::settings::PasteImageFormat::Webp).unwrap();
		assert_eq!(&Webp[..4], b"RIFF");
		assert_eq!(&Webp[8..12], b"WEBP");

	}

	#[test]
	fn alt_or_ctrl_shift_at_the_drop_makes_shortcuts_when_the_source_allows_links() {

		#[cfg(target_os = "linux")]
		use crate::gpui_platform_windows;
		use gpui_platform_windows::dnd_hint::{COPY, LINK, MOVE};
		let All = COPY | MOVE | LINK;
		assert!(super::drop_makes_links(false, false, true, All), "Alt");
		assert!(super::drop_makes_links(true, true, false, All), "Ctrl+Shift");
		assert!(!super::drop_makes_links(true, false, false, All), "Ctrl: a copy");
		assert!(!super::drop_makes_links(false, true, false, All), "Shift: a move");
		assert!(!super::drop_makes_links(false, false, false, All));
		assert!(!super::drop_makes_links(false, false, true, COPY), "a copy-only source (an archive) is copied");

	}
	use super::{
		MENU_7Z, MENU_BULK_RENAME, MENU_CLEAR_TAGS, MENU_COPY_NAME, MENU_COPY_PATH, MENU_COPY_STEM, MENU_EXTRACT_HERE, MENU_EXTRACT_PICK, MENU_EXTRACT_SMART, MENU_EXTRACT_TO,
		MENU_NEW_FOLDER, MENU_NEW_TAB, MENU_NEW_TEXT, MENU_OPEN_LOCATION, MENU_OTHER_COPY, MENU_OTHER_MOVE, MENU_OTHER_OPEN, MENU_PASTE,
		MENU_PIN, MENU_REFRESH, MENU_SHELF, MENU_TAGS, MENU_TERMINAL, MENU_TERMINAL_ADMIN, MENU_ZIP, classic_extra_shown, classic_outcome_opens_rename,
	};
	use crate::settings::MenuPrefs;
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;

	const ITEMS: [u32; 20] = [
		MENU_OPEN_LOCATION,
		MENU_NEW_TAB,
		MENU_PIN,
		MENU_TERMINAL,
		MENU_TERMINAL_ADMIN,
		MENU_COPY_PATH,
		MENU_COPY_NAME,
		MENU_COPY_STEM,
		MENU_BULK_RENAME,
		MENU_EXTRACT_HERE,
		MENU_EXTRACT_SMART,
		MENU_EXTRACT_TO,
		MENU_EXTRACT_PICK,
		MENU_ZIP,
		MENU_7Z,
		MENU_TAGS,
		MENU_SHELF,
		MENU_OTHER_OPEN,
		MENU_OTHER_COPY,
		MENU_OTHER_MOVE,
	];
	const BACKGROUND: [u32; 8] = [MENU_REFRESH, MENU_NEW_FOLDER, MENU_NEW_TEXT, MENU_PASTE, MENU_TERMINAL, MENU_TERMINAL_ADMIN, MENU_COPY_PATH, MENU_COPY_NAME];

	fn shown(Ids: &[u32], Background: bool, Mp: &MenuPrefs) -> Vec<u32> {
		Ids.iter().copied().filter(|&Id| classic_extra_shown(Id, Background, Mp)).collect()
	}

	fn all_off() -> MenuPrefs {
		MenuPrefs {
			open_in_new_tab: false,
			open_in_new_window: false,
			copy_path: false,
			create_shortcut: false,
			pin: false,
			compress: false,
			tags: false,
			select: false,
			shelf: false,
			terminal: false,
			..MenuPrefs::default()
		}
	}

	#[test]
	fn classic_menu_follows_menu_prefs() {

		let On = MenuPrefs::default();
		assert_eq!(shown(&ITEMS, false, &On), ITEMS.to_vec());
		assert_eq!(shown(&BACKGROUND, true, &On), BACKGROUND.to_vec());

		let Off = all_off();
		assert_eq!(shown(&ITEMS, false, &Off), vec![MENU_OPEN_LOCATION, MENU_BULK_RENAME, MENU_OTHER_OPEN, MENU_OTHER_COPY, MENU_OTHER_MOVE]);
		let WithoutTerminal: Vec<u32> = BACKGROUND.iter().copied().filter(|&Id| Id != MENU_TERMINAL && Id != MENU_TERMINAL_ADMIN).collect();
		assert_eq!(shown(&BACKGROUND, true, &Off), WithoutTerminal);

		let One = |F: fn(&mut MenuPrefs)| {
			let mut Mp = MenuPrefs::default();
			F(&mut Mp);
			ITEMS.iter().copied().filter(|&Id| !classic_extra_shown(Id, false, &Mp)).collect::<Vec<_>>()
		};
		assert_eq!(One(|m| m.open_in_new_tab = false), vec![MENU_NEW_TAB]);
		assert_eq!(One(|m| m.pin = false), vec![MENU_PIN]);
		assert_eq!(One(|m| m.terminal = false), vec![MENU_TERMINAL, MENU_TERMINAL_ADMIN]);
		assert_eq!(One(|m| m.copy_path = false), vec![MENU_COPY_PATH, MENU_COPY_NAME, MENU_COPY_STEM]);
		assert_eq!(One(|m| m.copy_name = false), vec![MENU_COPY_NAME, MENU_COPY_STEM]);
		assert!(!classic_extra_shown(MENU_COPY_NAME, true, &MenuPrefs { copy_name: false, ..MenuPrefs::default() }));
		assert_eq!(
			One(|m| m.compress = false),
			vec![MENU_EXTRACT_HERE, MENU_EXTRACT_SMART, MENU_EXTRACT_TO, MENU_EXTRACT_PICK, MENU_ZIP, MENU_7Z]
		);
		assert_eq!(One(|m| m.tags = false), vec![MENU_TAGS]);
		assert_eq!(One(|m| m.shelf = false), vec![MENU_SHELF]);
		assert!(classic_extra_shown(MENU_REFRESH, true, &On));
		assert!(!classic_extra_shown(MENU_REFRESH, true, &MenuPrefs { refresh: false, ..MenuPrefs::default() }));
		assert!(classic_extra_shown(MENU_CLEAR_TAGS, false, &On));
		assert!(!classic_extra_shown(MENU_CLEAR_TAGS, false, &MenuPrefs { tags: false, ..MenuPrefs::default() }));
		assert!(One(|m| m.open_in_new_window = false).is_empty());
		assert!(One(|m| m.create_shortcut = false).is_empty());
		assert!(One(|m| m.select = false).is_empty());

	}

	#[test]
	fn classic_new_item_outcomes_open_a_rename_box() {

		use fw_win::ctxmenu::MenuOutcome;
		assert!(classic_outcome_opens_rename(&MenuOutcome::Rename));
		assert!(classic_outcome_opens_rename(&MenuOutcome::Custom(MENU_NEW_FOLDER)));
		assert!(classic_outcome_opens_rename(&MenuOutcome::NewFolder));
		assert!(classic_outcome_opens_rename(&MenuOutcome::Custom(MENU_NEW_TEXT)));
		assert!(classic_outcome_opens_rename(&MenuOutcome::NewFile(std::path::PathBuf::from(r"C:\a\New Text Document.txt"))));
		assert!(!classic_outcome_opens_rename(&MenuOutcome::Custom(MENU_PASTE)));
		assert!(!classic_outcome_opens_rename(&MenuOutcome::Custom(MENU_TERMINAL)));
		assert!(!classic_outcome_opens_rename(&MenuOutcome::Dismissed));
		assert!(!classic_outcome_opens_rename(&MenuOutcome::Invoked("open".into())));

	}

	fn tree(Root: &std::path::Path) {

		std::fs::create_dir_all(Root.join("Gün1/derin")).unwrap();
		std::fs::create_dir_all(Root.join("Gün2")).unwrap();
		std::fs::create_dir_all(Root.join("bos")).unwrap();
		std::fs::write(Root.join("kok.txt"), b"kok").unwrap();
		std::fs::write(Root.join("Gün1/a.mp4"), b"a1").unwrap();
		std::fs::write(Root.join("Gün1/derin/a.mp4"), b"a2").unwrap();
		std::fs::write(Root.join("Gün2/b.mp4"), b"b").unwrap();

	}

	fn listing(Root: &std::path::Path) -> Vec<(String, Option<Vec<u8>>)> {

		let mut Out = Vec::new();
		let mut Stack = vec![Root.to_path_buf()];
		while let Some(D) = Stack.pop() {
			for E in std::fs::read_dir(&D).unwrap().flatten() {
				let Rel = E.path().strip_prefix(Root).unwrap().to_string_lossy().into_owned();
				if E.path().is_dir() {
					Stack.push(E.path());
					Out.push((Rel, None));
				} else {
					Out.push((Rel, Some(std::fs::read(E.path()).unwrap())));
				}
			}
		}
		Out.sort();
		Out

	}

	#[test]
	fn flatten_undo_redo() {

		let Root = std::env::temp_dir().join(format!("fw-flatten-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		tree(&Root);
		let Before = listing(&Root);
		let t = fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));

		let mut Rec = Flattened::default();
		assert!(flatten(&Root, &t, &mut Rec).unwrap());
		let Flat = listing(&Root);
		assert_eq!(Flat.iter().filter(|(_, c)| c.is_none()).count(), 0, "{Flat:?}");
		assert_eq!(Flat.len(), 4, "{Flat:?}");
		assert!(Root.join("a (2).mp4").exists());
		assert_eq!(Rec.moves.len(), 3);
		assert_eq!(Rec.removed.len(), 4);

		assert!(unflatten(&Rec).unwrap());
		assert_eq!(listing(&Root), Before);

		assert!(reflatten(&Rec).unwrap());
		assert_eq!(listing(&Root), Flat);

		std::fs::remove_file(Root.join("b.mp4")).unwrap();
		assert!(unflatten(&Rec).is_err());
		assert!(Root.join("Gün1/derin/a.mp4").exists() && Root.join("Gün1/a.mp4").exists());
		let _ = std::fs::remove_dir_all(&Root);

	}
}

pub(crate) fn short_shortcut_name(Target: &std::path::Path) -> Option<String> {

	if !crate::settings::SHORT_SHORTCUT_NAMES.load(std::sync::atomic::Ordering::Relaxed) {
		return None;
	}
	short_name(Target, Target.is_dir())

}

fn short_name(Target: &std::path::Path, IsDir: bool) -> Option<String> {

	let Name = if IsDir { Target.file_name() } else { Target.file_stem() };
	Name.map(|n| n.to_string_lossy().into_owned())

}

pub(crate) fn make_shortcuts(Paths: &[std::path::PathBuf], Dir: &std::path::Path) {

	let mut Made = Vec::new();
	for p in Paths {
		let Stem = short_shortcut_name(p).or_else(|| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| t!("Kısayol").into());
		let mut Link = Dir.join(format!("{Stem}.lnk"));
		let mut n = 2;
		while Link.exists() {
			Link = Dir.join(format!("{Stem} ({n}).lnk"));
			n += 1;
		}
		match fw_win::shortcut::create(&Link, p) {
			Ok(()) => Made.push(Link),
			Err(E) => log::warn!("shortcut {Link:?}: {E:#}"),
		}
	}
	if !Made.is_empty() {
		crate::undo::push(crate::undo::UndoOp::CreatedAll { paths: Made });
	}

}

pub(crate) fn drop_makes_links(Ctrl: bool, Shift: bool, Alt: bool, Allowed: u32) -> bool {
	(Alt || (Ctrl && Shift)) && Allowed & gpui_platform_windows::dnd_hint::LINK != 0
}

pub(crate) fn drop_keys() -> (bool, bool, bool) {

	#[cfg(windows)]
	unsafe {
		use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
		(GetAsyncKeyState(VK_CONTROL.0 as i32) < 0, GetAsyncKeyState(VK_SHIFT.0 as i32) < 0, GetAsyncKeyState(VK_MENU.0 as i32) < 0)
	}
	#[cfg(not(windows))]
	(false, false, false)

}

pub(crate) fn drop_transfer(Sources: &[std::path::PathBuf], Dest: &std::path::Path, Ctrl: bool, Shift: bool) -> fw_win::fileops::Transfer {

	use gpui_platform_windows::dnd_hint;
	let kind = fw_win::dnd::default_transfer(Sources, Dest, Ctrl, Shift);
	if kind == fw_win::fileops::Transfer::Move && dnd_hint::allowed() & dnd_hint::MOVE == 0 { fw_win::fileops::Transfer::Copy } else { kind }

}

pub(crate) fn drop_on_handler(Target: PathBuf, Files: Vec<PathBuf>, Window: &mut Window, Cx: &mut App) {

	let Window = Window.window_handle();
	let (Tx, Rx) = futures::channel::oneshot::channel();
	fw_win::sta::run(move |Owner| {
		let _ = Tx.send(fw_win::sendto::drop_on(Owner, &Target, &Files));
	});
	Cx.spawn(async move |Cx| {
		if let Ok(Err(Failure)) = Rx.await {
			let _ = Window.update(Cx, |_, Window, Cx| crate::program_launch::launch_error(Failure, Window, Cx));
		}
	}).detach();

}

pub(crate) fn drop_on_program(Program: PathBuf, Files: Vec<PathBuf>, Window: &mut Window, Cx: &mut App) {

	let (Ctrl, Shift, Alt) = drop_keys();
	let Links = drop_makes_links(Ctrl, Shift, Alt, gpui_platform_windows::dnd_hint::allowed());
	let Ctrl = Ctrl || gpui_platform_windows::dnd_hint::allowed() & gpui_platform_windows::dnd_hint::MOVE == 0;
	let Window = Window.window_handle();
	let (Tx, Rx) = futures::channel::oneshot::channel();
	std::thread::spawn(move || {
		let Args = Files.iter().map(|p| crate::program_launch::Arg::Path(p.as_os_str().to_owned())).collect();
		let Result = crate::program_launch::launch(Program, Args, None);
		let _ = Tx.send((Files, Result));
	});
	Cx.spawn(async move |Cx| {
		let Ok((Files, Result)) = Rx.await else { return };
		match Result {
			Ok(Some(Dest)) if Links && !fw_win::ftp::is_ftp(&Dest) => {
				Cx.background_spawn(async move { make_shortcuts(&Files, &Dest) }).await;
			}
			Ok(Some(Dest)) if !fw_win::dnd::is_invalid_drop(&Files, &Dest) => {
				let kind = fw_win::dnd::default_transfer(&Files, &Dest, Ctrl, Shift);
				Cx.update(|Cx| crate::status_center::transfer(Cx, kind, Files, Dest));
			}
			Err(Failure) => {
				let _ = Window.update(Cx, |_, Window, Cx| crate::program_launch::launch_error(Failure, Window, Cx));
			}
			_ => {}
		}
	}).detach();

}

fn hidden_ext_for(E: &fw_core::Entry, Ext: crate::folder_view::ExtDisplay) -> Option<String> {
	(!E.is_dir() && Ext.hides(&E.ext)).then(|| E.name[E.stem_len()..].to_string())
}

#[cfg(test)]
mod drag_order_tests {
	use super::from_grabbed;

	#[test]
	fn a_drag_starts_with_the_grabbed_item_and_wraps_around() {

		assert_eq!(from_grabbed(vec![1, 2, 3, 4, 5, 6, 7, 8], Some(&4)), vec![4, 5, 6, 7, 8, 1, 2, 3]);
		assert_eq!(from_grabbed(vec![1, 2, 3], Some(&1)), vec![1, 2, 3]);
		assert_eq!(from_grabbed(vec![1, 2, 3], Some(&3)), vec![3, 1, 2]);
		assert_eq!(from_grabbed(vec![2, 5, 7], Some(&5)), vec![5, 7, 2]);
		assert_eq!(from_grabbed(vec![2, 5, 7], Some(&9)), vec![2, 5, 7]);
		assert_eq!(from_grabbed(vec![2, 5, 7], None), vec![2, 5, 7]);

	}
}

#[cfg(test)]
mod hidden_ext_tests {
	use super::hidden_ext_for;
	use crate::folder_view::ExtDisplay;
	use fw_core::{Entry, EntryKind};

	fn file(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 0, 0, 0, 0)
	}

	fn dir(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::Dir, 0, 0, 0, 0)
	}

	#[test]
	fn a_short_shortcut_name_drops_a_files_extension_only() {

		use super::short_name;
		use std::path::Path;
		assert_eq!(short_name(Path::new("/x/qwe.exe"), false).as_deref(), Some("qwe"));
		assert_eq!(short_name(Path::new("/x/photos.tar.gz"), false).as_deref(), Some("photos.tar"));
		assert_eq!(short_name(Path::new("/x/.gitignore"), false).as_deref(), Some(".gitignore"));
		assert_eq!(short_name(Path::new("/x/v1.2"), true).as_deref(), Some("v1.2"));
		assert_eq!(short_name(Path::new("/"), true), None);

	}

	#[test]
	fn shortcut_extension_is_preserved_for_rename_when_hidden() {

		let All = ExtDisplay { show: true, hide_shortcuts: false };
		let NoLinks = ExtDisplay { show: true, hide_shortcuts: true };
		let none = ExtDisplay { show: false, hide_shortcuts: false };

		assert_eq!(hidden_ext_for(&file("4-Media.lnk"), All), None);
		assert_eq!(hidden_ext_for(&file("4-Media.lnk"), NoLinks).as_deref(), Some(".lnk"));
		assert_eq!(hidden_ext_for(&file("Site.URL"), NoLinks).as_deref(), Some(".URL"));
		assert_eq!(hidden_ext_for(&file("Tool.AppRef-MS"), NoLinks).as_deref(), Some(".AppRef-MS"));
		assert_eq!(hidden_ext_for(&file("report.pdf"), NoLinks), None);
		assert_eq!(hidden_ext_for(&dir("dir.lnk"), NoLinks), None);
		assert_eq!(hidden_ext_for(&file(".lnk"), NoLinks), None);
		assert_eq!(hidden_ext_for(&file("report.pdf"), none).as_deref(), Some(".pdf"));

	}
}
