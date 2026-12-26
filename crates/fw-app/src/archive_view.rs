use std::collections::{BTreeMap, HashMap};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fw_core::{Entry, EntryKind};

use crate::t;

pub fn is_browsable(p: &Path) -> bool {

	let N = lower_name(p);
	ends_with_archive_suffix(&N)
		|| (N.ends_with(".001") && fw_archive::is_supported(p))

}

const ARCHIVE_SUFFIXES: [&str; 18] =
	[".zip", ".7z", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tzst", ".tar.bz2", ".tbz2", ".tbz", ".jar", ".apk", ".nupkg", ".vsix", ".rar", ".iso"];

fn lower_name(p: &Path) -> String {
	p.file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn ends_with_archive_suffix(N: &str) -> bool {
	ARCHIVE_SUFFIXES.iter().any(|S| N.ends_with(S)) || fw_archive::is_numbered_tar_name(N)
}

pub fn runs_as_program(p: &Path) -> bool {

	let N = lower_name(p);
	N.ends_with(".jar") || N.ends_with(".vsix")

}

pub fn is_browsable_by_name(p: &Path) -> bool {

	let N = lower_name(p);
	ends_with_archive_suffix(&N) || N.strip_suffix(".001").is_some_and(ends_with_archive_suffix)

}

pub fn may_be_archive_name(p: &Path) -> bool {
	is_browsable_by_name(p) || lower_name(p).ends_with(".001")
}

pub fn split_part(Name: &str) -> Option<(&'static str, u32)> {

	let (Base, Digits) = Name.rsplit_once('.')?;
	if Digits.len() < 3 || !Digits.bytes().all(|B| B.is_ascii_digit()) {
		return None;
	}
	let Base = Base.to_lowercase();
	let Ext: &'static str = ARCHIVE_SUFFIXES.iter().copied().find(|S| Base.len() > S.len() && Base.ends_with(S))?;
	Some((&Ext[1..], Digits.parse().ok()?))

}

pub fn first_part(p: &Path) -> Option<PathBuf> {

	let Name = p.file_name()?.to_str()?;
	let (_, N) = split_part(Name)?;
	let (Base, Digits) = Name.rsplit_once('.')?;
	(N > 1).then(|| p.with_file_name(format!("{Base}.{:0w$}", 1, w = Digits.len())))

}

pub fn is_change_of(Archive: &Path, Name: &str) -> bool {

	let A = lower_name(Archive);
	let N = Name.to_lowercase();
	if N == A {
		return true;
	}
	match A.strip_suffix("001").filter(|p| p.ends_with('.')) {
		Some(Prefix) => N.len() == Prefix.len() + 3 && N.starts_with(Prefix) && N[Prefix.len()..].bytes().all(|B| B.is_ascii_digit()),
		None => false,
	}

}

pub fn winrar() -> Option<PathBuf> {

	static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
	EXE.get_or_init(fw_archive::rar_exe).clone()

}

static PASSWORDS: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);
static REMEMBER_PASSWORDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_remember_passwords(Remember: bool) {

	REMEMBER_PASSWORDS.store(Remember, std::sync::atomic::Ordering::Relaxed);
	if !Remember {
		clear_passwords();
	}

}

pub fn remember_passwords() -> bool {
	REMEMBER_PASSWORDS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn clear_passwords() {
	if let Some(M) = PASSWORDS.lock().unwrap().as_mut() {
		M.clear();
	}
}

fn kept_by(Archive: &Path) -> PathBuf {

	let mut path = Archive.to_path_buf();
	let mut Inside = PathBuf::new();
	let Copies = NESTED_COPIES.lock().unwrap();
	for _ in 0..32 {
		let Some(((Outer, _, Inner), _)) = Copies.as_ref().and_then(|M| M.iter().find(|(_, Real)| **Real == path)) else { break };
		Inside = if Inside.as_os_str().is_empty() { Inner.clone() } else { Inner.join(&Inside) };
		path = Outer.clone();
	}
	if Inside.as_os_str().is_empty() { path } else { path.join(Inside) }

}

pub fn forget_if_not_remembered(Archive: &Path) {
	if !remember_passwords() {
		let Archive = &kept_by(Archive);
		if let Some(M) = PASSWORDS.lock().unwrap().as_mut() {
			M.remove(Archive);
		}
	}
}

pub fn set_password(Archive: &Path, Pw: Option<String>) {

	{
		let Kept = kept_by(Archive);
		let mut G = PASSWORDS.lock().unwrap();
		let M = G.get_or_insert_with(HashMap::new);
		match Pw {
			Some(p) => {
				M.insert(Kept, p);
			}
			None => {
				M.remove(&Kept);
			}
		}
	}
	if let Some(c) = LISTINGS.lock().unwrap().as_mut() {
		c.remove(Archive);
	}

}

pub fn options(Archive: &Path) -> fw_archive::Options {

	let Kept = kept_by(Archive);
	let Password = PASSWORDS.lock().unwrap().as_ref().and_then(|M| M.get(&Kept).cloned());
	fw_archive::Options { password: Password, ..Default::default() }

}

pub const PASSWORD_MARK: &str = "\u{1}pw:";

pub fn password_problem(E: &anyhow::Error) -> Option<bool> {
	E.chain().find_map(|c| c.downcast_ref::<fw_archive::PasswordError>()).map(|p| matches!(p, fw_archive::PasswordError::Wrong))
}

pub fn password_gate(Archive: &Path) -> Option<bool> {

	if !needs_password_kept(Archive) {
		return None;
	}
	let Opts = options(Archive);
	if Opts.password.is_none() {
		return Some(false);
	}
	match fw_archive::check_password(Archive, &Opts) {
		Err(E) if password_problem(&E).is_some() => {
			set_password(Archive, None);
			Some(true)
		}
		_ => None,
	}

}

fn needs_password_kept(Archive: &Path) -> bool {

	let M = mtime_ms(Archive);
	if let Some(&(t, B)) = PROBES.lock().unwrap().as_ref().and_then(|c| c.get(Archive)) {
		if t == M {
			return B;
		}
	}
	let Ok(B) = fw_archive::needs_password(Archive) else { return false };
	let mut G = PROBES.lock().unwrap();
	let c = G.get_or_insert_with(HashMap::new);
	if c.len() > 32 {
		c.clear();
	}
	c.insert(Archive.to_path_buf(), (M, B));
	B

}

pub fn needs_password_now(Archive: &Path) -> bool {

	if options(Archive).password.is_some() {
		return false;
	}
	let Real = if Archive.exists() { None } else { member_file(Archive) };
	let Archive = Real.as_deref().unwrap_or(Archive);
	options(Archive).password.is_none() && fw_archive::needs_password(Archive).unwrap_or(false)

}

static WRITING: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

fn writing(Archive: &Path, On: bool) {

	let mut G = WRITING.lock().unwrap();
	let M = G.get_or_insert_with(HashMap::new);
	if On {
		*M.entry(Archive.to_path_buf()).or_insert(0) += 1;
	} else if let Some(N) = M.get_mut(Archive) {
		*N -= 1;
		if *N == 0 {
			M.remove(Archive);
		}
	}

}

pub fn is_writing(Archive: &Path) -> bool {
	WRITING.lock().unwrap().as_ref().is_some_and(|M| M.contains_key(Archive))
}

fn finish_write(Archive: &Path, Cx: &mut gpui::App) {

	writing(Archive, false);
	forget(Archive);
	crate::workspace::reread_archive(Archive, Cx);

}

fn nested_refusal(Cx: &mut gpui::App, Archive: &Path, Place: &Path) -> bool {

	if !nested_place(Archive, Place) {
		return false;
	}
	crate::status_center::start(Cx, t!("İç içe arşiv salt okunur").to_string(), |_| {
		Err(anyhow::anyhow!(t!("İç içe arşiv salt okunur")))
	});
	true

}

pub fn add_into(Cx: &mut gpui::App, Archive: PathBuf, Inner: PathBuf, Sources: Vec<PathBuf>) {

	if nested_refusal(Cx, &Archive, &Inner) {
		return;
	}
	let Title = format!("{} {} → {}", t!("Arşive ekleniyor:"), crate::i18n::items(Sources.len()), fw_core::history::display_name(&Archive));
	let InnerDir = Inner.to_string_lossy().replace('\\', "/").trim_matches('/').to_string();
	let (Started, Done) = (Archive.clone(), Archive);
	let Asks: Arc<Mutex<Option<bool>>> = Arc::default();
	let (AsksDone, Again) = (Asks.clone(), Sources.clone());
	crate::status_center::start_with(
		Cx,
		Title,
		move |t| {
			writing(&Started, true);
			let Cancel = t.cancel.clone();
			let Opts = options(&Started);
			let Added = (|| {
				let Some(Answers) = ask_clashes(&t, &Started, &Sources, &InnerDir, &Opts)? else { return Ok(false) };
				let TakenAs = |Top: &str| Answers.get(Top).cloned().unwrap_or(fw_archive::Taken::KeepBoth);
				let mut Prog = crate::status_center::archive_progress_pub(&t);
				fw_archive::add_with(&Started, &Sources, &InnerDir, &Opts, &TakenAs, &mut Prog, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed)).map(|_| true)
			})();
			match Added {
				Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
				Err(E) if password_problem(&E).is_some() => {
					set_password(&Started, None);
					*Asks.lock().unwrap() = password_problem(&E);
					Ok(false)
				}
				R => R,
			}
		},
		Some(Box::new(move |_, Cx| {
			finish_write(&Done, Cx);
			let Some(Wrong) = AsksDone.lock().unwrap().take() else { return };
			let (Archive, Inner, Sources) = (Done.clone(), Inner.clone(), Again.clone());
			crate::status_center::ask_password_in_front(Cx, Done, Wrong, move |Cx| add_into(Cx, Archive.clone(), Inner.clone(), Sources.clone()));
		})),
	);

}

fn ask_clashes(
	t: &fw_win::fileops::Tracker,
	Archive: &Path,
	Sources: &[PathBuf],
	InnerDir: &str,
	Opts: &fw_archive::Options,
) -> anyhow::Result<Option<std::collections::HashMap<String, fw_archive::Taken>>> {

	use fw_win::fastcopy::{Conflict, Resolve};
	let mut Answers = std::collections::HashMap::new();
	let Clashes = fw_archive::add_clashes(Archive, Sources, InnerDir, Opts)?;
	let Some(Ask) = t.ask.as_ref().filter(|_| !Clashes.is_empty()) else { return Ok(Some(Answers)) };
	let List: Vec<(String, Conflict)> = Clashes
		.into_iter()
		.filter_map(|(Top, There)| {
			let Src = Sources.iter().find(|S| S.file_name().is_some_and(|N| N.to_string_lossy() == Top))?.clone();
			let M = std::fs::metadata(&Src).ok();
			let DstTime = (There.modified_ms > 0).then(|| std::time::UNIX_EPOCH + std::time::Duration::from_millis(There.modified_ms as u64));
			let Dst = There.path.split('/').fold(Archive.to_path_buf(), |p, c| p.join(c));
			let c = Conflict {
				src: Src,
				dst: Dst,
				src_dir: M.as_ref().is_some_and(|M| M.is_dir()),
				dst_dir: There.is_dir,
				src_size: M.as_ref().map_or(0, |M| M.len()),
				dst_size: There.size,
				src_time: M.and_then(|M| M.modified().ok()),
				dst_time: DstTime,
			};
			Some((Top, c))
		})
		.collect();
	let Conflicts: Vec<Conflict> = List.iter().map(|(_, c)| c.clone()).collect();
	let Some(Resolved) = Ask(&Conflicts) else { return Ok(None) };
	for ((Top, _), R) in List.into_iter().zip(Resolved) {
		let Taken = match R {
			Resolve::Replace => fw_archive::Taken::Replace,
			Resolve::Skip => fw_archive::Taken::Skip,
			Resolve::KeepBoth => fw_archive::Taken::KeepBoth,
			Resolve::As(Name) => fw_archive::Taken::As(Name),
		};
		Answers.insert(Top, Taken);
	}
	Ok(Some(Answers))

}

pub fn rename_inside(Cx: &mut gpui::App, Archive: PathBuf, Inner: String, NewName: String) {

	if nested_refusal(Cx, &Archive, Path::new(&Inner).parent().unwrap_or(Path::new(""))) {
		return;
	}
	let Title = format!("{} {} → {NewName}", t!("Arşivde yeniden adlandırılıyor:"), Inner.rsplit('/').next().unwrap_or_default());
	let (Started, Done) = (Archive.clone(), Archive);
	crate::status_center::start_with(
		Cx,
		Title,
		move |t| {
			writing(&Started, true);
			let Cancel = t.cancel.clone();
			let Opts = options(&Started);
			let mut Prog = crate::status_center::archive_progress_pub(&t);
			match fw_archive::rename(&Started, &Inner, &NewName, &Opts, &mut Prog, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed)) {
				Ok(_) => Ok(true),
				Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
				Err(E) => Err(E),
			}
		},
		Some(Box::new(move |_, Cx| finish_write(&Done, Cx))),
	);

}

pub fn mkdir_inside(Cx: &mut gpui::App, Archive: PathBuf, InnerDir: String, Name: String) {

	if nested_refusal(Cx, &Archive, Path::new(&InnerDir)) {
		return;
	}
	let Title = format!("{} {Name}", t!("Arşivde klasör oluşturuluyor:"));
	let (Started, Done) = (Archive.clone(), Archive);
	crate::status_center::start_with(
		Cx,
		Title,
		move |t| {
			writing(&Started, true);
			let Cancel = t.cancel.clone();
			let Opts = options(&Started);
			let mut Prog = crate::status_center::archive_progress_pub(&t);
			match fw_archive::create_dir(&Started, &InnerDir, &Name, &Opts, &mut Prog, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed)) {
				Ok(_) => Ok(true),
				Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
				Err(E) => Err(E),
			}
		},
		Some(Box::new(move |_, Cx| finish_write(&Done, Cx))),
	);

}

pub fn unique_name(Base: &str, Ext: &str, Taken: &[String]) -> String {

	let Lower: Vec<String> = Taken.iter().map(|t| t.to_lowercase()).collect();
	let mut N = 1;
	loop {
		let Cand = if N == 1 { format!("{Base}{Ext}") } else { format!("{Base} ({N}){Ext}") };
		if !Lower.contains(&Cand.to_lowercase()) {
			return Cand;
		}
		N += 1;
	}

}

pub fn delete_inside(Cx: &mut gpui::App, Archive: PathBuf, Inners: Vec<String>) {

	if Inners.iter().any(|I| nested_refusal(Cx, &Archive, Path::new(I).parent().unwrap_or(Path::new("")))) {
		return;
	}
	let Title = format!("{} {} ← {}", t!("Arşivden siliniyor:"), crate::i18n::items(Inners.len()), fw_core::history::display_name(&Archive));
	let (Started, Done) = (Archive.clone(), Archive);
	crate::status_center::start_with(
		Cx,
		Title,
		move |t| {
			writing(&Started, true);
			let Cancel = t.cancel.clone();
			let Opts = options(&Started);
			let mut Prog = crate::status_center::archive_progress_pub(&t);
			match fw_archive::delete(&Started, &Inners, &Opts, &mut Prog, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed)) {
				Ok(_) => Ok(true),
				Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
				Err(E) => Err(E),
			}
		},
		Some(Box::new(move |_, Cx| finish_write(&Done, Cx))),
	);

}

pub fn ask_password(Archive: PathBuf, Wrong: bool, Window: &mut gpui::Window, Cx: &mut gpui::App, Then: impl Fn(&mut gpui::App) + 'static) {

	use crate::prompt::{Button, Kind};
	let Msg = if Wrong { t!("Parola yanlış. Tekrar deneyin.") } else { t!("Bu arşiv parola ile korunuyor.") };
	let Name = fw_core::history::display_name(&Archive);
	crate::prompt::show_secret(
		format!("{} — {Name}", t!("Parola")),
		Some(Msg.to_string()),
		t!("Parola").to_string(),
		vec![
			Button::new(t!("Tamam"), Kind::Primary, move |text, _, Cx| {
				let pw = text.unwrap_or_default();
				if pw.is_empty() {
					return Err(t!("Parola boş olamaz").to_string());
				}
				set_password(&Archive, Some(pw));
				Then(Cx);
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);

}

pub fn is_browsable_path(p: &Path) -> bool {
	p.ancestors().any(is_browsable)
}

pub fn is_browsable_path_by_name(p: &Path) -> bool {
	p.ancestors().any(is_browsable_by_name)
}

pub fn open_archive_by_name(Place: &Path) -> Option<PathBuf> {

	let mut Archives = Place.ancestors().filter(|A| is_browsable_by_name(A));
	let Archive = Archives.next()?;
	Archives.next().is_none().then(|| Archive.to_path_buf())

}

pub fn split(path: &Path) -> Option<(PathBuf, PathBuf)> {
	crate::nav_touch::archive_split(&crate::nav_touch::RealDisk, path)
}

pub fn split_inside(path: &Path) -> Option<(PathBuf, PathBuf)> {
	split(path).filter(|(_, Inner)| !Inner.as_os_str().is_empty())
}

pub fn holds(Archive: &Path, Place: &Path) -> bool {

	let A = fw_core::navtree::norm(Archive);
	let p = fw_core::navtree::norm(Place);
	p == A || (p.len() > A.len() && p.starts_with(&A) && p.as_bytes()[A.len()] == b'\\')

}

pub fn watch_plan(path: &Path) -> Option<(PathBuf, PathBuf)> {

	let (Archive, _) = split(path)?;
	Some((Archive.parent()?.to_path_buf(), Archive))

}

type Listing = Arc<Vec<fw_archive::ArchiveEntry>>;

static LISTINGS: Mutex<Option<HashMap<PathBuf, (i64, Listing)>>> = Mutex::new(None);
static PROBES: Mutex<Option<HashMap<PathBuf, (i64, bool)>>> = Mutex::new(None);

fn mtime_ms(p: &Path) -> i64 {
	std::fs::metadata(p)
		.and_then(|M| M.modified())
		.ok()
		.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
		.map(|D| D.as_millis() as i64)
		.unwrap_or(0)
}

fn listing(Archive: &Path) -> anyhow::Result<Listing> {

	let M = mtime_ms(Archive);
	{
		let G = LISTINGS.lock().unwrap();
		if let Some((t, L)) = G.as_ref().and_then(|c| c.get(Archive)) {
			if *t == M {
				return Ok(L.clone());
			}
		}
	}
	let Opts = options(Archive);
	forget_if_not_remembered(Archive);
	let L: Listing = Arc::new(fw_archive::list_with(Archive, &Opts)?);
	let mut G = LISTINGS.lock().unwrap();
	let c = G.get_or_insert_with(HashMap::new);
	if c.len() > 32 {
		c.clear();
	}
	c.insert(Archive.to_path_buf(), (M, L.clone()));
	Ok(L)

}

static NESTED_COPIES: Mutex<Option<HashMap<(PathBuf, i64, PathBuf), PathBuf>>> = Mutex::new(None);

fn is_file_member(Archive: &Path, Inner: &Path) -> bool {

	let Want = Inner.to_string_lossy().replace('\\', "/");
	let Want = Want.trim_matches('/');
	listing(Archive).is_ok_and(|Es| Es.iter().any(|E| !E.is_dir && E.path.replace('\\', "/").trim_matches('/') == Want))

}

fn nested_at(Archive: &Path, Inner: &Path) -> Option<(PathBuf, PathBuf)> {

	let mut Prefix = PathBuf::new();
	let mut Rest = Inner.components();
	for Comp in Inner.components() {
		Rest.next();
		Prefix.push(Comp.as_os_str());
		if is_browsable_by_name(&Prefix) && is_file_member(Archive, &Prefix) {
			return Some((Prefix, Rest.collect()));
		}
	}
	None

}

fn nested_place(Archive: &Path, Place: &Path) -> bool {
	nested_at(Archive, Place).is_some()
}

fn taken_out(Dir: &Path, Inner: &Path) -> Option<PathBuf> {

	use std::path::Component;
	Inner.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)).then(|| Dir.join(Inner))

}

fn nested_copy(Archive: &Path, Inner: &Path, cancelled: &dyn Fn() -> bool) -> Option<PathBuf> {

	let Key = (Archive.to_path_buf(), mtime_ms(Archive), Inner.to_path_buf());
	if let Some(p) = NESTED_COPIES.lock().unwrap().as_ref().and_then(|M| M.get(&Key).cloned()).filter(|p| p.exists()) {
		return Some(p);
	}
	clean_temp();
	static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
	let Stem = Archive.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis()).unwrap_or(0);
	let N = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let Dir = temp_root().join(format!("{Stem}-nested-{Stamp:x}{N}"));
	let mut Opts = options(Archive);
	Opts.only = vec![Inner.to_string_lossy().replace('\\', "/")];
	if fw_archive::extract_with(Archive, &Dir, &Opts, &mut |_| {}, cancelled).is_err() {
		let _ = std::fs::remove_dir_all(&Dir);
		return None;
	}
	let Some(Real) = taken_out(&Dir, Inner).filter(|p| p.exists()) else {
		let _ = std::fs::remove_dir_all(&Dir);
		return None;
	};
	let mut G = NESTED_COPIES.lock().unwrap();
	let M = G.get_or_insert_with(HashMap::new);
	if M.len() > 64 {
		M.clear();
	}
	M.insert(Key, Real.clone());
	Some(Real)

}

pub(crate) fn resolved(Archive: PathBuf, Inner: PathBuf) -> (PathBuf, PathBuf) {
	resolved_with(Archive, Inner, &|| false)
}

pub(crate) fn resolved_with(Archive: PathBuf, Inner: PathBuf, cancelled: &dyn Fn() -> bool) -> (PathBuf, PathBuf) {
	match nested_at(&Archive, &Inner) {
		Some((Member, Rest)) => match nested_copy(&Archive, &Member, cancelled) {
			Some(Real) => resolved_with(Real, Rest, cancelled),
			None => (Archive, Inner),
		},
		None => (Archive, Inner),
	}
}

pub fn member_file(path: &Path) -> Option<PathBuf> {
	member_file_with(path, &|| false)
}

pub fn member_file_with(path: &Path, cancelled: &dyn Fn() -> bool) -> Option<PathBuf> {

	let (Archive, Inner) = split_inside(path)?;
	let (Real, Rest) = resolved_with(Archive.clone(), Inner, cancelled);
	(Real != Archive && Rest.as_os_str().is_empty()).then_some(Real)

}

pub fn forget(Archive: &Path) {

	if let Some(c) = LISTINGS.lock().unwrap().as_mut() {
		c.remove(Archive);
	}
	if let Some(c) = PROBES.lock().unwrap().as_mut() {
		c.remove(Archive);
	}
	if let Some(c) = LOOK_COPIES.lock().unwrap().as_mut() {
		c.retain(|(A, _, _), _| A != Archive);
	}
	if let Some(c) = NESTED_COPIES.lock().unwrap().as_mut() {
		c.retain(|(A, _, _), _| A != Archive);
	}

}

fn member_prefix(Inner: &Path) -> String {

	let path = Inner.to_string_lossy().replace('\\', "/");
	let mut Prefix = path.trim_matches('/').to_string();
	if !Prefix.is_empty() {
		Prefix.push('/');
	}
	Prefix

}

pub(crate) fn folder_size(Archive: &Path, Inner: &Path, cancelled: &dyn Fn() -> bool) -> Option<fw_win::foldersize::FolderSize> {

	let (Archive, Inner) = resolved(Archive.to_path_buf(), Inner.to_path_buf());
	let Entries = listing(&Archive).ok()?;
	folder_size_from_members(&Entries, &Inner, cancelled)

}

fn folder_size_from_members(
	Entries: &[fw_archive::ArchiveEntry],
	Inner: &Path,
	cancelled: &dyn Fn() -> bool,
) -> Option<fw_win::foldersize::FolderSize> {

	let Prefix = member_prefix(Inner);
	let mut Size = fw_win::foldersize::FolderSize::default();
	let mut Dirs = HashMap::new();
	for entry in Entries {
		if cancelled() {
			return None;
		}
		let path = entry.path.replace('\\', "/");
		let Some(Relative) = path.trim_matches('/').strip_prefix(&Prefix).filter(|Rest| !Rest.is_empty()) else { continue };
		let Directory = if entry.is_dir {
			Relative
		} else {
			Size.files += 1;
			Size.bytes = Size.bytes.saturating_add(entry.size);
			Relative.rsplit_once('/').map_or("", |(Parent, _)| Parent)
		};
		let mut Parent = 0;
		for Name in Directory.split('/').filter(|Name| !Name.is_empty()) {
			let NextId = Dirs.len() + 1;
			Parent = *Dirs.entry((Parent, Name.to_string())).or_insert(NextId);
		}
	}
	Size.dirs = Dirs.len() as u64;
	Some(Size)

}

pub fn list_inside(Archive: &Path, Inner: &Path) -> anyhow::Result<Vec<Entry>> {

	let L = listing(Archive)?;
	let Prefix = member_prefix(Inner);
	let mut Out: BTreeMap<String, Entry> = BTreeMap::new();
	for E in L.iter() {
		let p = E.path.replace('\\', "/");
		let Some(Rest) = p.trim_matches('/').strip_prefix(&Prefix).filter(|Rest| !Rest.is_empty()) else { continue };
		match Rest.split_once('/') {
			Some((Dir, _)) => {
				Out.entry(Dir.to_lowercase()).or_insert_with(|| Entry::new(Dir, EntryKind::Dir, 0, E.modified_ms, 0, 0x10));
			}
			None => {
				let kind = if E.is_dir { EntryKind::Dir } else { EntryKind::File };
				let Attrs = if E.is_dir { 0x10 } else { 0x01 | if E.encrypted { fw_core::attrs::ENCRYPTED } else { 0 } };
				Out.insert(Rest.to_lowercase(), Entry::new(Rest, kind, E.size, E.modified_ms, 0, Attrs));
			}
		}
	}
	Ok(Out.into_values().collect())

}

pub fn search_inside(Archive: &Path, Inner: &Path, Root: &Path, IsMatch: &dyn Fn(&str) -> bool, Max: usize) -> anyhow::Result<Vec<(Entry, PathBuf)>> {
	Ok(matching(&listing(Archive)?, &member_prefix(Inner), Root, IsMatch, Max))
}

fn matching(List: &[fw_archive::ArchiveEntry], Prefix: &str, Root: &Path, IsMatch: &dyn Fn(&str) -> bool, Max: usize) -> Vec<(Entry, PathBuf)> {

	let mut Out = Vec::new();
	let mut Folders = std::collections::HashSet::new();
	for E in List {
		let p = E.path.replace('\\', "/");
		let Some(Rest) = p.trim_matches('/').strip_prefix(Prefix).filter(|Rest| !Rest.is_empty()) else { continue };
		let Parts: Vec<&str> = Rest.split('/').collect();
		let mut At = Root.to_path_buf();
		for (I, Name) in Parts.iter().enumerate() {
			if Out.len() >= Max {
				return Out;
			}
			let IsDir = I + 1 < Parts.len() || E.is_dir;
			let Here = At.join(Name);
			if (!IsDir || Folders.insert(Here.to_string_lossy().to_lowercase())) && IsMatch(Name) {
				let Attrs = if IsDir { 0x10 } else { 0x01 | if E.encrypted { fw_core::attrs::ENCRYPTED } else { 0 } };
				let (kind, Size) = if IsDir { (EntryKind::Dir, 0) } else { (EntryKind::File, E.size) };
				Out.push((Entry::new(Name, kind, Size, E.modified_ms, 0, Attrs), At.clone()));
			}
			At = Here;
		}
	}
	Out

}

pub(crate) fn temp_root() -> PathBuf {
	std::env::temp_dir().join("foldwick-arsiv")
}

static DRAGGED: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

pub(crate) fn note_dragged(Members: &[PathBuf], Copies: &[PathBuf]) {
	if let Ok(mut D) = DRAGGED.lock() {
		*D = Copies.iter().cloned().zip(Members.iter().cloned()).collect();
	}
}

pub(crate) fn dragged_members(Sources: &[PathBuf]) -> Option<Vec<PathBuf>> {

	let D = DRAGGED.lock().ok()?;
	Sources.iter().map(|S| D.iter().find(|(Copy, _)| Copy == S).map(|(_, M)| M.clone())).collect()

}

pub fn extract_items(Paths: &[PathBuf], cancelled: &dyn Fn() -> bool, Progress: &mut dyn FnMut(fw_archive::Progress)) -> anyhow::Result<Vec<PathBuf>> {
	extract_items_max(Paths, None, cancelled, Progress)
}

const AUTO_COPY_MAX: u64 = PREVIEW_EXTRACT_RESTED_MAX + (64 << 20);

pub fn extract_items_max(Paths: &[PathBuf], MaxBytes: Option<u64>, cancelled: &dyn Fn() -> bool, Progress: &mut dyn FnMut(fw_archive::Progress)) -> anyhow::Result<Vec<PathBuf>> {

	clean_temp();
	let mut Out: Vec<PathBuf> = Paths.to_vec();
	let mut Groups: Vec<(PathBuf, Vec<usize>, Vec<PathBuf>)> = Vec::new();
	for (I, p) in Paths.iter().enumerate() {
		if p.exists() {
			continue;
		}
		let Some((A, Inner)) = split(p) else { continue };
		let (Ra, Rinner) = resolved_with(A.clone(), Inner.clone(), cancelled);
		if cancelled() {
			return Err(fw_archive::Cancelled.into());
		}
		let (A, Inner) = if Rinner.as_os_str().is_empty() { (A, Inner) } else { (Ra, Rinner) };
		match Groups.iter_mut().find(|G| G.0 == A) {
			Some(G) => {
				G.1.push(I);
				G.2.push(Inner);
			}
			None => Groups.push((A, vec![I], vec![Inner])),
		}
	}
	static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
	for (Archive, Idx, Inners) in Groups {
		let Stem = Archive.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
		let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis()).unwrap_or(0);
		let N = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		let Dir = temp_root().join(format!("{Stem}-{Stamp:x}{N}"));
		let mut Opts = options(&Archive);
		Opts.only = Inners.iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect();
		Opts.max_bytes = MaxBytes;
		if let Err(E) = fw_archive::extract_with(&Archive, &Dir, &Opts, Progress, cancelled) {
			let _ = std::fs::remove_dir_all(&Dir);
			return Err(E);
		}
		for (I, Inner) in Idx.into_iter().zip(Inners) {
			let Some(p) = taken_out(&Dir, &Inner).filter(|p| p.exists()) else {
				let _ = std::fs::remove_dir_all(&Dir);
				anyhow::bail!("{}: {}", t!("Arşivde bulunamadı"), Inner.display());
			};
			Out[I] = p;
		}
	}
	Ok(Out)

}

const TEMP_MAX_BYTES: u64 = 2 << 30;

fn folder_bytes(path: &Path) -> u64 {

	let Ok(Rd) = std::fs::read_dir(path) else { return 0 };
	let mut Total = 0u64;
	for E in Rd.flatten() {
		let Ok(kind) = E.file_type() else { continue };
		if kind.is_dir() {
			Total = Total.saturating_add(folder_bytes(&E.path()));
		} else if kind.is_file() {
			if let Ok(M) = E.metadata() {
				Total = Total.saturating_add(M.len());
			}
		}
	}
	Total

}

pub fn clean_temp() {

	static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let Now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis() as u64).unwrap_or(0);
	let Last = LAST.load(std::sync::atomic::Ordering::Relaxed);
	if Now.saturating_sub(Last) < 60_000 || LAST.compare_exchange(Last, Now, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed).is_err() {
		return;
	}
	clean_temp_in(&temp_root(), TEMP_MAX_BYTES);

}

pub(crate) const CUT_WAITS: &str = ".foldwick-cut-waits";

pub(crate) fn mark_on_clipboard(Copies: &[PathBuf]) {

	let Sequence = fw_win::clipboard::sequence().to_string();
	let Root = temp_root();
	let Folders: std::collections::HashSet<_> = Copies.iter().filter_map(|p| p.strip_prefix(&Root).ok()?.components().next()).collect();
	for Folder in Folders {
		let Marked = std::fs::File::create_new(Root.join(Folder).join(".foldwick-on-clipboard")).and_then(|mut F| F.write_all(Sequence.as_bytes()));
		if let Err(E) = Marked {
			log::warn!("clipboard: the copies could not be marked: {E}");
		}
	}

}

fn on_clipboard(Folder: &Path) -> bool {

	let Mark = Folder.join(".foldwick-on-clipboard");
	if !std::fs::symlink_metadata(&Mark).is_ok_and(|M| M.is_file() && M.len() <= 10) {
		return false;
	}
	let mut Text = String::new();
	std::fs::File::open(&Mark).is_ok_and(|F| F.take(10).read_to_string(&mut Text).is_ok()) && Text == fw_win::clipboard::sequence().to_string()

}

fn clean_temp_in(Root: &Path, MaxBytes: u64) {

	let Ok(Rd) = std::fs::read_dir(Root) else { return };
	let Old = std::time::Duration::from_secs(2 * 24 * 3600);
	let mut Folders: Vec<(std::time::SystemTime, PathBuf, u64)> = Vec::new();
	for E in Rd.flatten() {
		let Ok(M) = E.metadata() else { continue };
		if !M.is_dir() {
			continue;
		}
		let Made = M.created().or_else(|_| M.modified()).unwrap_or(std::time::UNIX_EPOCH);
		if Made.elapsed().is_ok_and(|A| A > Old) {
			let _ = std::fs::remove_dir_all(E.path());
		} else if !E.path().join(CUT_WAITS).exists() && !on_clipboard(&E.path()) {
			Folders.push((Made, E.path(), folder_bytes(&E.path())));
		}
	}
	Folders.sort_by_key(|F| F.0);
	let mut Total: u64 = Folders.iter().map(|F| F.2).fold(0, u64::saturating_add);
	for (_, path, Bytes) in Folders {
		if Total <= MaxBytes {
			break;
		}
		if std::fs::remove_dir_all(&path).is_ok() {
			Total = Total.saturating_sub(Bytes);
		}
	}

}

pub fn open_items(Cx: &mut gpui::App, Paths: Vec<PathBuf>) {

	if Paths.is_empty() {
		return;
	}
	let Title = format!("{} {}", t!("Arşivden açılıyor:"), names(&Paths));
	crate::status_center::start(Cx, Title, move |t| {
		let Cancel = t.cancel.clone();
		let mut Prog = crate::status_center::archive_progress_pub(&t);
		let Real = match extract_items(&Paths, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed), &mut Prog) {
			Ok(R) => R,
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => return Ok(false),
			Err(E) => return Err(E),
		};
		for p in Real {
			fw_win::openrules::open(&p)?;
		}
		Ok(true)
	});

}

pub(crate) fn needs_extract(Paths: &[PathBuf]) -> bool {
	Paths.iter().any(|p| !p.exists() && split_inside(p).is_some())
}

pub fn with_real_items(Cx: &mut gpui::App, Paths: Vec<PathBuf>, Action: impl FnOnce(Vec<PathBuf>) -> anyhow::Result<()> + Send + 'static) {

	if Paths.is_empty() {
		return;
	}
	if !needs_extract(&Paths) {
		if let Err(E) = Action(Paths) {
			log::warn!("open: {E:#}");
		}
		return;
	}
	let Title = format!("{} {}", t!("Arşivden açılıyor:"), names(&Paths));
	crate::status_center::start(Cx, Title, move |t| {
		let Cancel = t.cancel.clone();
		let mut Prog = crate::status_center::archive_progress_pub(&t);
		let Real = match extract_items(&Paths, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed), &mut Prog) {
			Ok(R) => R,
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => return Ok(false),
			Err(E) => return Err(E),
		};
		Action(Real)?;
		Ok(true)
	});

}

pub(crate) fn dropped_from_inside(Sources: &[PathBuf]) -> bool {
	Sources.first().is_some_and(|p| is_browsable_path_by_name(p)) && needs_extract(Sources)
}

pub(crate) fn extract_dropped(Cx: &mut gpui::App, Sources: Vec<PathBuf>, Then: impl FnOnce(Vec<PathBuf>, &mut gpui::App) + 'static) {

	let (Tx, Rx) = futures::channel::oneshot::channel();
	with_real_items(Cx, Sources, move |Real| {
		fw_win::dnd::mark_copy_only(&Real, std::time::Duration::from_secs(60));
		let _ = Tx.send(Real);
		Ok(())
	});
	Cx.spawn(async move |Cx| {
		if let Ok(Real) = Rx.await {
			Cx.update(|Cx| Then(Real, Cx));
		}
	})
	.detach();

}

static PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) struct Pending;
impl Pending {
	pub(crate) fn begin() -> Pending {

		PENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
		Pending

	}
}
impl Drop for Pending {
	fn drop(&mut self) {
		PENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
	}
}

pub(crate) fn copy_pending() -> bool {
	PENDING.load(std::sync::atomic::Ordering::SeqCst) > 0 && !fw_win::clipboard::can_paste()
}

pub fn copy_items(Cx: &mut gpui::App, Paths: Vec<PathBuf>) {

	if Paths.is_empty() {
		return;
	}
	let (Tx, Rx) = std::sync::mpsc::channel();
	fw_win::sta::run(move |Owner| {
		if let Err(E) = fw_win::clipboard::clear(Owner) {
			log::warn!("clipboard: {E:#}");
		}
		let _ = Tx.send(fw_win::clipboard::sequence());
	});
	let Title = format!("{} {}", t!("Arşivden kopyalanıyor:"), names(&Paths));
	let pending = Pending::begin();
	crate::status_center::start(Cx, Title, move |t| {
		let _pending = pending;
		let Seq = Rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(0);
		let Cancel = t.cancel.clone();
		let mut Prog = crate::status_center::archive_progress_pub(&t);
		let Real = match extract_items(&Paths, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed), &mut Prog) {
			Ok(R) => R,
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => return Ok(false),
			Err(E) => return Err(E),
		};
		if fw_win::clipboard::sequence() != Seq {
			return Ok(true);
		}
		let (Tx, Rx) = std::sync::mpsc::channel();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::set_files(Owner, &Real, fw_win::fileops::Transfer::Copy).map(|()| mark_on_clipboard(&Real)));
		});
		Rx.recv().map_err(|_| anyhow::anyhow!("pano"))??;
		Ok(true)
	});

}

static LOOK_COPIES: Mutex<Option<HashMap<(PathBuf, i64, PathBuf), PathBuf>>> = Mutex::new(None);

const LOOK_FOLLOW_MAX: u64 = 64 << 20;

pub fn look_send(path: PathBuf, Size: u64, Follow: bool) {

	use crate::look::ipc::{Msg, send};
	if !Follow {
		fw_win::look::win::allow_any_foreground();
	}
	let Msg = move |p: PathBuf| if Follow { Msg::Follow(p) } else { Msg::Toggle(p) };
	if path.exists() || split(&path).is_none() {
		send(Msg(path), !Follow);
		return;
	}
	if Follow && Size > LOOK_FOLLOW_MAX {
		return;
	}
	std::thread::spawn(move || {
		if let Some(Real) = real_copy(&path) {
			send(Msg(Real), !Follow);
		}
	});

}

pub fn real_copy(path: &Path) -> Option<PathBuf> {
	real_copy_with(path, &|| false)
}

pub fn real_copy_with(path: &Path, cancelled: &dyn Fn() -> bool) -> Option<PathBuf> {

	let (Archive, Inner) = split(path)?;
	let Key = (Archive.clone(), mtime_ms(&Archive), Inner);
	if let Some(p) = LOOK_COPIES.lock().unwrap().as_ref().and_then(|M| M.get(&Key).cloned()).filter(|p| p.exists()) {
		return Some(p);
	}
	match extract_items_max(&[path.to_path_buf()], Some(AUTO_COPY_MAX), cancelled, &mut |_| {}) {
		Ok(mut V) => {
			let p = V.pop()?;
			let mut G = LOOK_COPIES.lock().unwrap();
			let M = G.get_or_insert_with(HashMap::new);
			if M.len() > 256 {
				M.clear();
			}
			M.insert(Key, p.clone());
			Some(p)
		}
		Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => None,
		Err(E) => {
			log::warn!("archive item {path:?}: {E:#}");
			None
		}
	}

}

pub const PREVIEW_EXTRACT_MAX: u64 = LOOK_FOLLOW_MAX;

pub const PREVIEW_EXTRACT_RESTED_MAX: u64 = 1 << 30;

pub const PREVIEW_REST: std::time::Duration = std::time::Duration::from_millis(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneCopy {
	AtOnce,
	Rested,
	Asked,
}

pub fn pane_copy(Size: u64) -> PaneCopy {
	if Size <= PREVIEW_EXTRACT_MAX {
		PaneCopy::AtOnce
	} else if Size <= PREVIEW_EXTRACT_RESTED_MAX {
		PaneCopy::Rested
	} else {
		PaneCopy::Asked
	}
}

fn names(Paths: &[PathBuf]) -> String {
	match Paths {
		[One] => One.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
		_ => crate::i18n::items(Paths.len()),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_jar_or_vsix_starts_its_program_and_other_zips_open_as_folders() {

		assert!(runs_as_program(Path::new(r"C:\Burp\burpsuite_desktop_v2026.11.2.JAR")));
		assert!(runs_as_program(Path::new("ext.vsix")));
		for p in ["a.zip", "app.apk", "pkg.nupkg", "a.jar.zip"] {
			assert!(!runs_as_program(Path::new(p)), "{p}");
			assert!(is_browsable(Path::new(p)), "{p}");
		}

	}

	fn coded_zip(Names: &[&[u8]]) -> Vec<u8> {

		use std::io::Write as _;
		let Letters: Vec<String> = Names
			.iter()
			.zip('a'..)
			.map(|(N, c)| if N.ends_with(b"/") { format!("{}/", c.to_string().repeat(N.len() - 1)) } else { c.to_string().repeat(N.len()) })
			.collect();
		let mut W = fw_archive::ZipWriter::new(std::io::Cursor::new(Vec::new()));
		for Name in &Letters {
			if Name.ends_with('/') {
				W.add_directory(Name.as_str(), fw_archive::SimpleFileOptions::default()).unwrap();
			} else {
				W.start_file(Name.as_str(), fw_archive::SimpleFileOptions::default()).unwrap();
				W.write_all(b"1").unwrap();
			}
		}
		let mut Bytes = W.finish().unwrap().into_inner();
		for (From, To) in Letters.iter().zip(Names) {
			for At in 0..Bytes.len() - From.len() {
				if Bytes[At..].starts_with(From.as_bytes()) {
					Bytes[At..At + To.len()].copy_from_slice(To);
				}
			}
		}
		Bytes

	}

	fn listed(Zip: &std::path::Path) -> Vec<String> {

		let mut V: Vec<String> = fw_archive::list(Zip).unwrap().into_iter().map(|E| E.path.trim_end_matches('/').to_string()).collect();
		V.sort();
		V

	}

	#[test]
	fn a_letter_with_a_backslash_in_it_is_no_folder() {

		crate::i18n::set(crate::i18n::Lang::En);
		let Dir = std::env::temp_dir().join(format!("fw-backslash-zip-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Zip = Dir.join("old.zip");
		let Japanese: [&[u8]; 3] = [b"\x95\x5C/", b"\x95\x5C/\x83\x5C\x81\x5B\x83\x58\x88\xEA\x97\x97.txt", b"\x97\x5C\x92\xE8\x95\x5C.txt"];
		let Chinese: [&[u8]; 3] = [b"\xA5\x5C\xBD\xD2/", b"\xA5\x5C\xBD\xD2/\xB3\x5C\xA5\x69\xBB\xA1\xA9\xFA.txt", b"\xA6\xA8\xA5\x5C.txt"];
		for (Names, Folder, Inside, Beside) in
			[(Japanese, "表", "ソース一覧.txt", "予定表.txt"), (Chinese, "功課", "許可說明.txt", "成功.txt")]
		{
			std::fs::write(&Zip, coded_zip(&Names)).unwrap();
			let mut Want = vec![Folder.to_string(), format!("{Folder}/{Inside}"), Beside.to_string()];
			Want.sort();
			assert_eq!(listed(&Zip), Want);

			let Out = Dir.join(Folder);
			fw_archive::extract(&Zip, &Out, &mut |_| {}, &|| false).unwrap();
			assert!(Out.join(Folder).join(Inside).is_file() && Out.join(Beside).is_file());

			fw_archive::delete(&Zip, &[Beside.to_string()], &Default::default(), &mut |_| {}, &|| false).unwrap();
			Want.retain(|N| N != Beside);
			assert_eq!(listed(&Zip), Want);
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_chinese_zip_shows_its_names_in_any_region() {

		crate::i18n::set(crate::i18n::Lang::En);
		let Dir = std::env::temp_dir().join(format!("fw-gbk-zip-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Zip = Dir.join("old.zip");
		let Gbk: [&[u8]; 3] = [b"\xC7\xA8\xD2\xC6/", b"\xC7\xA8\xD2\xC6/\xBB\xE1\xD2\xE9\xBC\xC7\xC2\xBC.txt", b"\xD5\xD5\xC6\xAC.txt"];
		std::fs::write(&Zip, coded_zip(&Gbk)).unwrap();
		assert_eq!(listed(&Zip), ["照片.txt", "迁移", "迁移/会议记录.txt"]);

		let Out = Dir.join("out");
		fw_archive::extract(&Zip, &Out, &mut |_| {}, &|| false).unwrap();
		assert!(Out.join("迁移").join("会议记录.txt").is_file() && Out.join("照片.txt").is_file());

		fw_archive::delete(&Zip, &["迁移".to_string()], &Default::default(), &mut |_| {}, &|| false).unwrap();
		assert_eq!(listed(&Zip), ["照片.txt"]);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_split_archives_parts_are_known_by_name() {

		assert_eq!(split_part("AmazingGame.zip.004"), Some(("zip", 4)));
		assert_eq!(split_part("Holiday photos.TAR.GZ.002"), Some(("tar.gz", 2)));
		assert_eq!(split_part("backup.7z.0012"), Some(("7z", 12)));
		assert_eq!(split_part("backup.001"), None);
		assert_eq!(split_part("notes.txt.003"), None);
		assert_eq!(split_part("backup.zip.04"), None);
		assert_eq!(first_part(Path::new(r"C:\d\AmazingGame.zip.004")), Some(PathBuf::from(r"C:\d\AmazingGame.zip.001")));
		assert_eq!(first_part(Path::new("backup.7z.0012")), Some(PathBuf::from("backup.7z.0001")));
		assert_eq!(first_part(Path::new("backup.7z.001")), None);

	}

	#[test]
	fn numbered_tar_downloads_can_be_browsed_by_name() {

		assert!(is_browsable_by_name(Path::new("Project.TAR (1).GZ")));
		assert!(is_browsable_by_name(Path::new("project.tar (12).xz.001")));
		assert!(!is_browsable_by_name(Path::new("notes (1).gz")));
		assert!(!is_browsable_by_name(Path::new("project.tar (draft).gz")));

	}

	#[test]
	fn archived_folder_size_counts_descendants_from_the_listing() {

		let Item = |path: &str, Size, IsDir| fw_archive::ArchiveEntry {
			path: path.into(), size: Size, is_dir: IsDir, packed: 0, modified_ms: 0, encrypted: false, is_link: false,
		};
		let Entries = [
			Item("album/photos/", 0, true),
			Item("album/photos/front.jpg", 5, false),
			Item("album\\photos\\day\\second.jpg", 11, false),
			Item("album/photos/day/", 0, true),
			Item("album/photos/empty/", 0, true),
			Item("album/photos/nested/sub/note.txt", 13, false),
			Item("album/photos-old/large.jpg", 999, false),
		];
		let Inner = Path::new(r"album\photos");
		let Size = folder_size_from_members(&Entries, Inner, &|| false).unwrap();
		assert_eq!(Size, fw_win::foldersize::FolderSize { bytes: 29, files: 3, dirs: 4, allocated: None });
		assert_eq!(folder_size_from_members(&Entries, Path::new("album/photos/empty"), &|| false), Some(Default::default()));
		assert_eq!(folder_size_from_members(&Entries, Inner, &|| true), None);

	}

	#[test]
	fn the_pane_extracts_small_members_at_once_big_ones_after_a_rest_and_huge_ones_only_when_asked() {

		assert_eq!(pane_copy(0), PaneCopy::AtOnce);
		assert_eq!(pane_copy(64 << 20), PaneCopy::AtOnce);
		assert_eq!(pane_copy((64 << 20) + 1), PaneCopy::Rested);
		assert_eq!(pane_copy(1 << 30), PaneCopy::Rested);
		assert_eq!(pane_copy((1 << 30) + 1), PaneCopy::Asked);

	}

	#[test]
	fn a_place_in_an_archive_is_told_from_one_that_only_begins_the_same() {

		let Zip = Path::new(r"C:\data\paket.zip");
		assert!(holds(Zip, Zip));
		assert!(holds(Zip, Path::new(r"c:\DATA\paket.zip\in\alt")));
		assert!(!holds(Zip, Path::new(r"C:\data\paket.zip2")));
		assert!(!holds(Zip, Path::new(r"C:\data\paket")));

	}

	#[test]
	fn a_change_of_the_archive_or_any_volume_of_its_split_set_is_told() {

		let Zip = Path::new(r"C:\data\p.zip");
		assert!(is_change_of(Zip, "P.ZIP"));
		assert!(!is_change_of(Zip, "p.zip.part"));
		let Set = Path::new(r"C:\data\p.7z.001");
		assert!(is_change_of(Set, "p.7z.001"));
		assert!(is_change_of(Set, "p.7z.002"));
		assert!(!is_change_of(Set, "p.7z.01"));
		assert!(!is_change_of(Set, "p.7z.0001"));
		assert!(!is_change_of(Set, "p.7z.002.tmp"));

	}

	#[test]
	fn forgetting_an_archive_drops_the_listing_it_cached() {

		let Base = std::env::temp_dir().join(format!("fw-av-forget-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let One = Base.join("bir.txt");
		std::fs::write(&One, b"1").unwrap();
		let Zip = Base.join("p.zip");
		fw_archive::compress(&[One], &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		let names = |Es: Vec<Entry>| Es.into_iter().map(|E| E.name.to_string()).collect::<Vec<_>>();
		assert_eq!(names(list_inside(&Zip, Path::new("")).unwrap()), ["bir.txt"]);
		let Date = std::fs::metadata(&Zip).unwrap().modified().unwrap();
		let Two = Base.join("iki.txt");
		std::fs::write(&Two, b"2").unwrap();
		fw_archive::add(&Zip, &[Two], "", &fw_archive::Options::default(), &mut |_| {}, &|| false).unwrap();
		std::fs::OpenOptions::new().write(true).open(&Zip).unwrap().set_times(std::fs::FileTimes::new().set_modified(Date)).unwrap();
		assert_eq!(names(list_inside(&Zip, Path::new("")).unwrap()), ["bir.txt"], "the date says nothing has changed");
		forget(&Zip);
		assert_eq!(names(list_inside(&Zip, Path::new("")).unwrap()), ["bir.txt", "iki.txt"]);
		std::fs::remove_dir_all(&Base).unwrap();

	}

	#[test]
	fn the_password_probe_is_kept_by_the_date_and_dropped_when_the_archive_is_forgotten() {

		let Base = std::env::temp_dir().join(format!("fw-av-probe-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let One = Base.join("bir.txt");
		std::fs::write(&One, b"1").unwrap();
		let Zip = Base.join("p.zip");
		fw_archive::compress(&[One.clone()], &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		assert_eq!(password_gate(&Zip), None);
		let Date = std::fs::metadata(&Zip).unwrap().modified().unwrap();
		let Locked = Base.join("locked.zip");
		let Opts = fw_archive::CompressOptions { password: Some("x".into()), ..Default::default() };
		fw_archive::compress_with(&[One], &Locked, fw_archive::Format::Zip, 5, &Opts, &mut |_| {}, &|| false).unwrap();
		std::fs::rename(&Locked, &Zip).unwrap();
		std::fs::OpenOptions::new().write(true).open(&Zip).unwrap().set_times(std::fs::FileTimes::new().set_modified(Date)).unwrap();
		assert_eq!(password_gate(&Zip), None, "the date says nothing has changed");
		forget(&Zip);
		assert_eq!(password_gate(&Zip), Some(false), "a password is needed");
		std::fs::remove_dir_all(&Base).unwrap();

	}

	#[test]
	fn an_archive_is_not_inside_itself() {

		let Dir = std::env::temp_dir().join(format!("fw-av-inside-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Zip = Dir.join("paket.zip");
		let mut Eocd = b"PK".to_vec();
		Eocd.resize(22, 0);
		std::fs::write(&Zip, Eocd).unwrap();
		assert!(split(&Zip).is_some_and(|(_, inner)| inner.as_os_str().is_empty()), "the root still splits");
		assert_eq!(split_inside(&Zip), None);
		assert_eq!(split_inside(&Zip.join("a.txt")), Some((Zip.clone(), PathBuf::from("a.txt"))));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn the_extract_button_inside_an_archive_finds_the_archive_file() {

		let Zip = PathBuf::from(r"C:\x\Animatronic Eyes.zip");
		assert_eq!(open_archive_by_name(&Zip), Some(Zip.clone()));
		assert_eq!(open_archive_by_name(&Zip.join("parts").join("eye")), Some(Zip.clone()));
		assert_eq!(open_archive_by_name(Path::new(r"C:\x\y.tar.gz\a")), Some(PathBuf::from(r"C:\x\y.tar.gz")));
		assert_eq!(open_archive_by_name(Path::new(r"C:\x\parts")), None);
		assert_eq!(open_archive_by_name(&Zip.join("B.zip").join("a")), None);

	}

	#[test]
	fn only_an_item_inside_an_archive_needs_extracting_before_it_opens() {

		let Dir = std::env::temp_dir().join(format!("fw-av-openwith-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Zip = Dir.join("paket.zip");
		let mut Eocd = b"PK\x05\x06".to_vec();
		Eocd.resize(22, 0);
		std::fs::write(&Zip, Eocd).unwrap();
		let Real = Dir.join("a.txt");
		std::fs::write(&Real, b"a").unwrap();
		assert!(needs_extract(&[Zip.join("a.txt")]));
		assert!(needs_extract(&[Real.clone(), Zip.join("alt").join("b.txt")]));
		assert!(dropped_from_inside(&[Zip.join("a.txt"), Zip.join("b.txt")]));
		assert!(!dropped_from_inside(std::slice::from_ref(&Zip)));
		assert!(!dropped_from_inside(std::slice::from_ref(&Real)));
		assert!(!dropped_from_inside(&[]));
		assert!(!needs_extract(&[Zip]));
		assert!(!needs_extract(&[Real]));
		assert!(!needs_extract(&[Dir.join("yok.txt")]));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_drag_out_of_an_archive_dropped_back_where_it_came_from_is_known_by_its_members() {

		let Zip = PathBuf::from(r"C:\a\paket.zip");
		let Members = vec![Zip.join("doc.txt"), Zip.join("sub").join("pic.png")];
		let Copies = vec![PathBuf::from(r"C:\t\paket-1\doc.txt"), PathBuf::from(r"C:\t\paket-1\sub\pic.png")];
		note_dragged(&Members, &Copies);
		assert_eq!(dragged_members(&Copies), Some(Members.clone()));
		assert_eq!(dragged_members(&Copies[..1]), Some(Members[..1].to_vec()));
		let Doc = dragged_members(&Copies[..1]).unwrap();
		assert!(fw_win::dnd::is_invalid_drop(&Doc, &Zip));
		assert!(!fw_win::dnd::is_invalid_drop(&Doc, &Zip.join("sub")));
		assert_eq!(dragged_members(&[Copies[0].clone(), PathBuf::from(r"C:\other.txt")]), None);

	}

	#[test]
	fn an_archive_inside_an_archive_opens_like_one_on_disk() {

		let Base = std::env::temp_dir().join(format!("fw-av-nested-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let Hello = Base.join("hello.txt");
		std::fs::write(&Hello, b"hello").unwrap();
		let Inner = Base.join("B.zip");
		fw_archive::compress(&[Hello], &Inner, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		let Top = Base.join("top.txt");
		std::fs::write(&Top, b"top").unwrap();
		let Outer = Base.join("A.zip");
		fw_archive::compress(&[Inner, Top], &Outer, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();

		let names = |Es: Vec<Entry>| Es.into_iter().map(|E| E.name.to_string()).collect::<Vec<_>>();
		assert_eq!(names(list_inside(&Outer, Path::new("")).unwrap()), ["B.zip", "top.txt"]);
		let (Real, Rest) = resolved(Outer.clone(), PathBuf::from("B.zip"));
		assert_ne!(Real, Outer);
		assert_eq!(Rest, PathBuf::new());
		assert_eq!(names(list_inside(&Real, &Rest).unwrap()), ["hello.txt"]);
		assert_eq!(resolved(Outer.clone(), PathBuf::from("B.zip")).0, Real);
		assert_eq!(member_file(&Outer.join("B.zip")), Some(Real.clone()));
		let Got = extract_items(&[Outer.join("B.zip").join("hello.txt")], &|| false, &mut |_| {}).unwrap();
		assert_eq!(std::fs::read(&Got[0]).unwrap(), b"hello");
		let Got = extract_items(&[Outer.join("B.zip")], &|| false, &mut |_| {}).unwrap();
		assert_eq!(Got[0].file_name().unwrap(), "B.zip");
		assert_eq!(names(list_inside(&Got[0], Path::new("")).unwrap()), ["hello.txt"]);
		assert!(nested_place(&Outer, Path::new("B.zip")));
		assert!(nested_place(&Outer, Path::new("B.zip").join("sub").as_path()));
		assert!(!nested_place(&Outer, Path::new("")));
		assert!(!nested_place(&Outer, Path::new("sub")));

		let Named = Base.join("x.zip");
		std::fs::create_dir_all(&Named).unwrap();
		std::fs::write(Named.join("a.txt"), b"a").unwrap();
		let Outer2 = Base.join("C.zip");
		fw_archive::compress(&[Named], &Outer2, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		let (Real2, Rest2) = resolved(Outer2.clone(), PathBuf::from("x.zip"));
		assert_eq!((Real2, Rest2), (Outer2.clone(), PathBuf::from("x.zip")));
		assert_eq!(names(list_inside(&Outer2, Path::new("x.zip")).unwrap()), ["a.txt"]);
		assert!(!nested_place(&Outer2, Path::new("x.zip")));
		assert_eq!(member_file(&Outer2.join("x.zip")), None);
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn cancel_stops_taking_a_nested_archive_out() {

		let Base = std::env::temp_dir().join(format!("fw-av-nested-cancel-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let Data = Base.join("data.bin");
		std::fs::write(&Data, vec![7u8; 3 << 20]).unwrap();
		let Inner = Base.join("Cn.zip");
		fw_archive::compress(&[Data], &Inner, fw_archive::Format::Zip, 0, &mut |_| {}, &|| false).unwrap();
		let Outer = Base.join("An.zip");
		fw_archive::compress(&[Inner], &Outer, fw_archive::Format::Zip, 0, &mut |_| {}, &|| false).unwrap();
		let Ours = || std::fs::read_dir(temp_root()).into_iter().flatten().filter_map(|E| E.ok()).filter(|E| E.file_name().to_string_lossy().starts_with("An-nested-")).map(|E| E.path()).collect::<Vec<_>>();
		for Old in Ours() {
			let _ = std::fs::remove_dir_all(Old);
		}
		assert_eq!(member_file_with(&Outer.join("Cn.zip"), &|| true), None);
		let Failure = extract_items(&[Outer.join("Cn.zip").join("data.bin")], &|| true, &mut |_| {}).unwrap_err();
		assert!(Failure.downcast_ref::<fw_archive::Cancelled>().is_some());
		assert_eq!(Ours().len(), 0);
		assert!(member_file_with(&Outer.join("Cn.zip"), &|| false).is_some());
		for Made in Ours() {
			let _ = std::fs::remove_dir_all(Made);
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn archives_nested_three_deep_and_a_tar_gz_in_a_zip_open() {

		let Base = std::env::temp_dir().join(format!("fw-av-deep-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let names = |Es: Vec<Entry>| Es.into_iter().map(|E| E.name.to_string()).collect::<Vec<_>>();
		let Pack = |Files: &[PathBuf], To: &Path, F: fw_archive::Format| fw_archive::compress(Files, To, F, 5, &mut |_| {}, &|| false).unwrap();
		let Deep = Base.join("deep.txt");
		std::fs::write(&Deep, b"deep").unwrap();
		let c = Base.join("C.zip");
		Pack(&[Deep], &c, fw_archive::Format::Zip);
		let Mid = Base.join("mid.txt");
		std::fs::write(&Mid, b"mid").unwrap();
		let B = Base.join("B.zip");
		Pack(&[c, Mid], &B, fw_archive::Format::Zip);
		let Top = Base.join("top.txt");
		std::fs::write(&Top, b"top").unwrap();
		let A = Base.join("A.zip");
		Pack(&[B, Top], &A, fw_archive::Format::Zip);
		let _ = std::fs::remove_file(Base.join("C.zip"));
		let _ = std::fs::remove_file(Base.join("B.zip"));

		let Place = A.join("B.zip");
		let (arc, Inner) = split(&Place).unwrap();
		let (Real, Rest) = resolved(arc, Inner);
		assert_eq!(names(list_inside(&Real, &Rest).unwrap()), ["C.zip", "mid.txt"]);
		let Place = A.join("B.zip").join("C.zip");
		let (arc, Inner) = split(&Place).unwrap();
		let (Real, Rest) = resolved(arc, Inner);
		assert_eq!(names(list_inside(&Real, &Rest).unwrap()), ["deep.txt"]);
		let Got = extract_items(&[A.join("B.zip").join("C.zip").join("deep.txt")], &|| false, &mut |_| {}).unwrap();
		assert_eq!(std::fs::read(&Got[0]).unwrap(), b"deep");

		let Src = Base.join("src");
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::write(Src.join("in_tar.txt"), b"t").unwrap();
		let Tgz = Base.join("T.tar.gz");
		Pack(&[Src.clone()], &Tgz, fw_archive::Format::TarGz);
		let Z = Base.join("Z.zip");
		Pack(&[Tgz], &Z, fw_archive::Format::Zip);
		let Place = Z.join("T.tar.gz");
		let (arc, Inner) = split(&Place).unwrap();
		let (Real, Rest) = resolved(arc, Inner);
		assert_eq!(names(list_inside(&Real, &Rest).unwrap()), ["src"]);
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn extracts_just_the_items_asked_for() {

		let Base = std::env::temp_dir().join(format!("fw-av-items-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let Src = Base.join("proje");
		std::fs::create_dir_all(Src.join("alt")).unwrap();
		std::fs::write(Src.join("a.txt"), b"a").unwrap();
		std::fs::write(Src.join("alt").join("b.txt"), b"bbb").unwrap();
		std::fs::write(Src.join("buyuk.bin"), vec![7u8; 300_000]).unwrap();
		let Zip = Base.join("arsiv.zip");
		fw_archive::compress(&[Src.clone()], &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();

		let Outside = Base.join("dis.txt");
		std::fs::write(&Outside, b"x").unwrap();
		let Asked = vec![Zip.join("proje").join("alt").join("b.txt"), Outside.clone(), Zip.join("proje").join("a.txt")];
		let Got = extract_items(&Asked, &|| false, &mut |_| {}).unwrap();
		assert_eq!(std::fs::read(&Got[0]).unwrap(), b"bbb");
		assert_eq!(Got[1], Outside);
		assert_eq!(std::fs::read(&Got[2]).unwrap(), b"a");
		let Root = Got[0].parent().unwrap().parent().unwrap().parent().unwrap();
		assert_eq!(Got[2].parent().unwrap().parent().unwrap(), Root);
		assert!(!Root.join("proje").join("buyuk.bin").exists());

		let Again = extract_items(&Asked[..1], &|| false, &mut |_| {}).unwrap();
		assert_ne!(Again[0], Got[0]);
		assert!(extract_items(&[Zip.join("yok.txt")], &|| false, &mut |_| {}).is_err());

		for p in [Root.to_path_buf(), Again[0].parent().unwrap().parent().unwrap().parent().unwrap().to_path_buf()] {
			let _ = std::fs::remove_dir_all(p);
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn temp_clean_keeps_only_the_newest_folders_that_fit() {

		let Base = std::env::temp_dir().join(format!("fw-av-clean-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		for Name in ["oldest", "middle", "newest"] {
			let Dir = Base.join(Name);
			std::fs::create_dir_all(Dir.join("inner")).unwrap();
			std::fs::write(Dir.join("inner").join("copy.bin"), vec![7u8; 40]).unwrap();
			std::thread::sleep(std::time::Duration::from_millis(2));
		}
		clean_temp_in(&Base, 80);
		assert!(!Base.join("oldest").exists());
		assert!(Base.join("middle").join("inner").join("copy.bin").exists());
		assert!(Base.join("newest").join("inner").join("copy.bin").exists());
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn temp_clean_leaves_a_cut_that_waits_for_its_paste() {

		let Base = std::env::temp_dir().join(format!("fw-av-clean-cut-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		for Name in ["cut", "middle", "newest"] {
			std::fs::create_dir_all(Base.join(Name)).unwrap();
			std::fs::write(Base.join(Name).join("copy.bin"), vec![7u8; 40]).unwrap();
			std::thread::sleep(std::time::Duration::from_millis(2));
		}
		std::fs::write(Base.join("cut").join(CUT_WAITS), b"").unwrap();
		clean_temp_in(&Base, 40);
		assert!(Base.join("cut").join("copy.bin").exists());
		assert!(!Base.join("middle").exists());
		assert!(Base.join("newest").join("copy.bin").exists());
		std::fs::remove_file(Base.join("cut").join(CUT_WAITS)).unwrap();
		clean_temp_in(&Base, 40);
		assert!(!Base.join("cut").exists(), "an ended cut is cleaned as before");
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn temp_clean_leaves_the_copies_on_the_clipboard() {

		let Base = std::env::temp_dir().join(format!("fw-av-clean-clip-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		for Name in ["pasted-over", "copied", "newest"] {
			std::fs::create_dir_all(Base.join(Name)).unwrap();
			std::fs::write(Base.join(Name).join("copy.bin"), vec![7u8; 40]).unwrap();
			std::thread::sleep(std::time::Duration::from_millis(2));
		}
		let Now = fw_win::clipboard::sequence();
		std::fs::write(Base.join("copied").join(".foldwick-on-clipboard"), Now.to_string()).unwrap();
		std::fs::write(Base.join("pasted-over").join(".foldwick-on-clipboard"), Now.wrapping_sub(1).to_string()).unwrap();
		clean_temp_in(&Base, 40);
		assert!(Base.join("copied").join("copy.bin").exists());
		assert!(!Base.join("pasted-over").exists(), "something else was copied since: cleaned as before");
		assert!(Base.join("newest").join("copy.bin").exists());
		let _ = std::fs::remove_dir_all(&Base);

	}

	static PASSWORD_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

	#[test]
	fn a_nested_archives_password_outlives_its_copy() {

		let _one = PASSWORD_TESTS.lock().unwrap_or_else(|E| E.into_inner());
		set_remember_passwords(true);
		let Base = std::env::temp_dir().join(format!("fw-av-nested-pw-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let Pack = |File: &Path, To: &Path| fw_archive::compress(&[File.to_path_buf()], To, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		let (c, B, A) = (Base.join("Cpw.zip"), Base.join("Bpw.zip"), Base.join("Apw.zip"));
		std::fs::write(Base.join("x.txt"), b"x").unwrap();
		Pack(&Base.join("x.txt"), &c);
		Pack(&c, &B);
		Pack(&B, &A);
		let Copy = |Place: &str| resolved(A.clone(), PathBuf::from(Place)).0;
		for Place in ["Bpw.zip", "Bpw.zip/Cpw.zip"] {
			let First = Copy(Place);
			set_password(&First, Some("pw".into()));
			assert_eq!(options(&First).password.as_deref(), Some("pw"));
			for Gone in [Copy("Bpw.zip"), First.clone()] {
				std::fs::remove_dir_all(Gone.parent().unwrap()).unwrap_or_default();
			}
			let Second = Copy(Place);
			assert_ne!(First, Second);
			assert_eq!(options(&Second).password.as_deref(), Some("pw"), "{Place}");
			assert_eq!(options(&A.join(Place.replace('/', "\\"))).password.as_deref(), Some("pw"), "{Place}");
			set_password(&Second, None);
			assert_eq!(options(&Second).password, None, "a wrong password is forgotten");
			let _ = std::fs::remove_dir_all(Second.parent().unwrap());
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn disabling_password_retention_clears_and_forgets_passwords() {

		let _one = PASSWORD_TESTS.lock().unwrap_or_else(|E| E.into_inner());
		let p = PathBuf::from("secret_test_3484.zip");
		set_remember_passwords(true);
		set_password(&p, Some("hunter2".into()));
		assert_eq!(options(&p).password.as_deref(), Some("hunter2"));
		forget_if_not_remembered(&p);
		assert_eq!(options(&p).password.as_deref(), Some("hunter2"), "kept while retention is on");

		set_remember_passwords(false);
		assert_eq!(options(&p).password, None);

		set_password(&p, Some("once".into()));
		assert_eq!(options(&p).password.as_deref(), Some("once"));
		forget_if_not_remembered(&p);
		assert_eq!(options(&p).password, None);

		set_remember_passwords(true);

	}
}

#[cfg(test)]
mod search_tests {
	use super::matching;
	use std::path::Path;

	#[test]
	fn a_member_named_like_another_place_is_not_looked_for_there() {

		let Dir = Path::new("out");
		assert_eq!(super::taken_out(Dir, Path::new("a/b.txt")), Some(Dir.join("a/b.txt")));
		assert_eq!(super::taken_out(Dir, Path::new("../b.txt")), None);
		assert_eq!(super::taken_out(Dir, Path::new("/b.txt")), None);
		#[cfg(windows)]
		for Bad in [r"C:\Windows\win.ini", "C:win.ini", r"\\server\share\x"] {
			assert_eq!(super::taken_out(Dir, Path::new(Bad)), None, "{Bad}");
		}

	}

	#[test]
	fn a_search_finds_files_and_unlisted_folders_below_the_place_searched() {

		let E = |path: &str, IsDir| fw_archive::ArchiveEntry { path: path.into(), size: 3, packed: 0, is_dir: IsDir, modified_ms: 0, encrypted: false, is_link: false };
		let List = [E("top/in/INSTALL.txt", false), E("top/in/other.dll", false), E("top/install_dir/a.bin", false), E("elsewhere/install.txt", false)];
		let Found = |Max| -> Vec<(String, bool, String)> {
			matching(&List, "top/", Path::new(r"C:\a.zip\top"), &|N| N.to_lowercase().contains("in"), Max)
				.into_iter()
				.map(|(E, p)| (E.name.to_string(), E.is_dir(), p.to_string_lossy().into_owned()))
				.collect()
		};
		let Row = |N: &str, D, p: &str| (N.to_string(), D, p.to_string());
		assert_eq!(
			Found(10),
			[Row("in", true, r"C:\a.zip\top"), Row("INSTALL.txt", false, r"C:\a.zip\top\in"), Row("install_dir", true, r"C:\a.zip\top"), Row("a.bin", false, r"C:\a.zip\top\install_dir")]
		);
		assert_eq!(Found(1).len(), 1);

	}
}
