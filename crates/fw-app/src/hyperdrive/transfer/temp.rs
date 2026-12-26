use super::*;
use std::fs;
use std::sync::atomic::AtomicBool;

pub(crate) fn automatic(Size: Option<u64>) -> bool {
	Size.is_some_and(|N| N <= crate::archive_view::PREVIEW_EXTRACT_MAX)
}

fn names_ok(Files: &[CloudPath]) -> bool {

	let mut Seen = HashSet::new();
	!Files.is_empty() && Files.iter().all(|File| {
		let Name = File.name();
		let Key = Name.to_uppercase();
		let Stem = Key.split('.').next().unwrap_or("").trim_end();
		!File.path().is_empty() && fw_win::sftp::local_name_ok(Name)
			&& !matches!(Stem, "CONIN$" | "CONOUT$" | "COM¹" | "COM²" | "COM³" | "LPT¹" | "LPT²" | "LPT³")
			&& Seen.insert(Key)
	})

}

fn primary() -> Option<PathBuf> {
	Some(crate::hyperdrive::data_dir()?.join("temporary"))
}

fn fallback() -> PathBuf {
	std::env::temp_dir().join("foldwick-cloud")
}

fn directory(Path: &Path) -> bool {
	fs::symlink_metadata(Path).ok().and_then(|M| local_info(M).ok()).is_some_and(|M| M.dir)
}

fn owned(Name: &str) -> bool {
	Name.strip_prefix("fw-").is_some_and(|S| S.len() == 32 && S.bytes().all(|B| B.is_ascii_hexdigit()))
}

pub(crate) fn clean() {
	for Root in primary().into_iter().chain([fallback()]) {
		if !directory(&Root) { continue; }
		let Ok(Items) = fs::read_dir(Root) else { continue };
		for Item in Items.flatten() {
			if !Item.file_name().to_str().is_some_and(owned) || !directory(&Item.path()) { continue; }
			let Age = Item.metadata().and_then(|M| M.created()).ok().and_then(|T| T.elapsed().ok());
			if Age.is_some_and(|D| D >= Duration::from_secs(2 * 86400)) {
				let _ = fs::remove_dir_all(Item.path());
			}
		}
	}
}

pub(crate) struct Copies {
	dir: PathBuf,
	pub paths: Vec<PathBuf>,
	pub bytes: u64,
	keep: bool,
}

impl Copies {
	fn new(Root: PathBuf) -> Result<Self> {

		let Id = super::edit::random_id().ok_or_else(unsafe_path)?;
		let Dir = Root.join(format!("fw-{Id:032x}"));
		Endpoint::parse(&Dir)?;
		fs::create_dir_all(&Root)?;
		if !directory(&Root) { return Err(unsafe_path()); }
		fs::create_dir(&Dir)?;
		Ok(Self { dir: Dir, paths: Vec::new(), bytes: 0, keep: false })

	}

	pub fn retain(&mut self) {
		self.keep = true;
	}

	fn mark(&self) -> bool {
		self.paths.iter().all(|P| fw_win::fileinfo::mark_downloaded(P, "").is_ok() && fw_win::fileinfo::zone_blocked(P))
	}

	fn relocate(&self, Cancel: &AtomicBool) -> Result<Option<Self>> {

		use std::io::{Read, Write};
		let mut Other = Self::new(fallback())?;
		let mut Buf = vec![0; 256 * 1024];
		for Path in &self.paths {
			let Dest = Other.dir.join(Path.file_name().ok_or_else(unsafe_path)?);
			let mut From = fs::File::open(Path)?;
			let mut To = fs::File::create_new(&Dest)?;
			loop {
				if Cancel.load(Ordering::Relaxed) { return Ok(None); }
				let N = From.read(&mut Buf)?;
				if N == 0 { break; }
				To.write_all(&Buf[..N])?;
			}
			if From.metadata()?.len() != To.metadata()?.len() { return Err(unsafe_path()); }
			Other.paths.push(Dest);
		}
		Other.bytes = self.bytes;
		if !Other.mark() { return Err(unsafe_path()); }
		Ok(Some(Other))

	}
}

impl Drop for Copies {
	fn drop(&mut self) {

		if self.keep { return; }
		let Dir = std::mem::take(&mut self.dir);
		let _ = std::thread::Builder::new().name("hyperdrive-clean".into()).spawn(move || {
			if directory(&Dir) { let _ = fs::remove_dir_all(Dir); }
		});

	}
}

fn verified(Info: Option<Info>, Expected: Option<u64>) -> bool {
	Info.is_some_and(|M| !M.dir && M.size.is_some() && (Expected.is_none() || Expected == M.size))
}

pub(crate) fn download(
	Generation: u64, Files: Vec<CloudPath>, Auto: bool, Tracker: &Tracker,
) -> Result<Option<Copies>> {

	if !names_ok(&Files) { return Err(unsafe_path()); }
	let Stopped = || Tracker.cancel.load(Ordering::Relaxed);
	if Stopped() { return Ok(None); }
	let mut Copies = Copies::new(primary().ok_or_else(unsafe_path)?)?;
	let Dest = Endpoint::Local(Copies.dir.clone());
	let Sources: Vec<_> = Files.into_iter().map(Endpoint::Cloud).collect();
	let session = Session::open(Generation, &Sources, &Dest)?;
	let Count = Sources.len() as u32;
	for (I, Src) in Sources.into_iter().enumerate() {
		if Stopped() { return Ok(None); }
		let Name = Src.name()?;
		let Dst = Dest.child(Name)?;
		let _reservation = Active::reserve(&Src, &Dst, false)?;
		Tracker.bytes.set(0, 0);
		(Tracker.on_progress)(Count, I as u32, Some(Name.to_owned()));
		let Info = session.inspect(&Src)?.filter(|M| !M.dir).ok_or_else(|| message(CloudError::Missing))?;
		if Stopped() { return Ok(None); }
		if Auto && !automatic(Info.size) {
			bail!("{}", t!("Dosya boyutu değişti veya okunamadı. Önizlemek için dosyayı indirin."));
		}
		if session.inspect(&Dst)?.is_some() { return Err(unsafe_path()); }
		let Job = Job { src: Src, dst: Dst, dir: false, size: Info.size, replace: false, kind: Transfer::Copy };
		if !session.submit(Request::Submit(&Job), Tracker, |Stats| {
			let (D, T) = progress(0, Stats, Some(0)).unwrap_or_default();
			Tracker.bytes.set(D, T);
			(Tracker.on_progress)(Count, I as u32, None);
		})? || Stopped() { return Ok(None); }
		let Local = session.inspect(&Job.dst)?;
		ensure!(verified(Local, Info.size), "{}", t!("hyperdrive indirilen dosyayı doğrulayamadı."));
		Copies.bytes = Copies.bytes.saturating_add(Local.and_then(|M| M.size).unwrap_or(0));
		Copies.paths.push(Job.dst.address());
		(Tracker.on_progress)(Count, I as u32 + 1, None);
	}
	if Stopped() { return Ok(None); }
	if !Copies.mark() {
		let Some(Other) = Copies.relocate(&Tracker.cancel).map_err(|_| anyhow!(t!("Windows İnternet bölgesi işareti iki geçici klasöre de yazılamadı. hyperdrive dosyayı paylaşmadı.")))? else { return Ok(None) };
		Copies = Other;
	}
	current(Generation).map_err(message)?;
	Ok((!Stopped()).then_some(Copies))

}

pub(crate) fn tracked(
	Generation: u64, Files: Vec<CloudPath>, Cx: &mut gpui::App,
	Done: impl FnOnce(Option<Copies>, &mut gpui::App) + 'static,
) -> Option<Arc<AtomicBool>> {

	use crate::status_center;
	let What = if Files.len() == 1 { Files[0].name().to_owned() } else { crate::i18n::items(Files.len()) };
	let Title = format!("hyperdrive · {} — {What}", t!("İndiriliyor"));
	let (Tx, Rx) = std::sync::mpsc::channel::<(Copies, Arc<AtomicBool>)>();
	let Id = status_center::start_with_id(Cx, Title, move |Tracker| {
		let Some(Copies) = download(Generation, Files, false, &Tracker)? else { return Ok(false) };
		Ok(Tx.send((Copies, Tracker.cancel.clone())).is_ok())
	}, Some(Box::new(move |IsOk, Cx| {
		let Result = Rx.try_recv().ok().filter(|(_, Stop)| IsOk && !Stop.load(Ordering::Relaxed)
			&& super::generation() == Some(Generation)).map(|(Copies, _)| Copies);
		Done(Result, Cx);
	})));
	status_center::mark_cloud(Cx, Id);
	status_center::cloud_cancel(Cx, Id)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn preview_requires_a_known_size_within_the_limit() {

		assert!(automatic(Some(0)));
		assert!(automatic(Some(64 << 20)));
		assert!(!automatic(Some((64 << 20) + 1)));
		assert!(!automatic(None));

	}

	#[test]
	fn no_devices_streams_or_ambiguous_files_in_a_drag() {

		let Root = CloudPath::root("work").unwrap();
		let Leaf = |S| Root.child(S).unwrap();
		assert!(names_ok(&[Leaf("İzmir.png"), Leaf("a.txt")]));
		assert!(!names_ok(&[Leaf("A.txt"), Leaf("a.TXT")]));
		for Name in ["CON", "COM¹.txt", "lpt2", "x:y", "a.", "a ", "CONOUT$.log"] {
			assert!(!names_ok(&[Leaf(Name)]));
		}

	}

	#[test]
	fn a_successful_job_alone_is_insufficient() {

		let File = Info { dir: false, size: Some(3), time: None };
		assert!(verified(Some(File), None));
		assert!(verified(Some(File), Some(3)));
		assert!(!verified(Some(File), Some(4)));
		assert!(!verified(Some(Info { dir: true, ..File }), None));
		assert!(!verified(None, None));

	}

	#[test]
	fn cleanup_only_recognizes_our_random_directory_names() {

		assert!(owned("fw-0123456789abcdef0123456789abcdef"));
		for Name in ["fw-", "temporary", "fw-0123456789abcdef0123456789abcdeg", "fw-0123456789abcdef0123456789abcdef.bak"] {
			assert!(!owned(Name));
		}

	}
}
