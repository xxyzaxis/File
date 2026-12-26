use super::*;

pub(crate) enum Edit {
	Create { base: String, dir: bool },
	Rename { old: String, new: String, dir: bool },
	Delete(Vec<(String, bool)>),
}

enum Method {
	Mkdir,
	DeleteFile,
	Purge,
}

pub(in crate::hyperdrive) struct Change {
	method: Method,
	item: CloudPath,
}

impl Change {
	fn child(Parent: &CloudPath, Name: &str, Method: Method) -> Result<Self> {
		Ok(Self { method: Method, item: Parent.child(Name).ok_or_else(unsafe_path)? })
	}

	pub(in crate::hyperdrive) fn parts(&self) -> (&'static str, Value, u64) {

		let Method = match self.method {
			Method::Mkdir => "operations/mkdir",
			Method::DeleteFile => "operations/deletefile",
			Method::Purge => "operations/purge",
		};
		(Method, json!({"fs": format!("{}:", self.item.remote()), "remote": self.item.path(), "_async": true}), MAX_REPLY)

	}
}

struct EmptyFile(PathBuf);

pub(super) fn random_id() -> Option<u128> {

	let Bytes = fw_win::helper::secret()?;
	Some(u128::from_le_bytes(Bytes[..16].try_into().ok()?))

}

impl EmptyFile {
	fn create() -> Result<Self> {

		let Failed = || anyhow!(t!("Boş dosya oluşturulamadı."));
		let Dir = crate::hyperdrive::data_dir().ok_or_else(Failed)?;
		let Id = random_id().ok_or_else(Failed)?;
		let Path = std::path::absolute(Dir).map_err(|_| Failed())?.join(format!("new-{Id:x}.tmp"));
		std::fs::File::create_new(&Path).map_err(|_| Failed())?;
		Ok(Self(Path))

	}
}

impl Drop for EmptyFile {
	fn drop(&mut self) {
		let _ = std::fs::remove_file(&self.0);
	}
}

fn new_name(Names: &HashMap<String, String>, Base: &str, Dir: bool) -> String {

	let Ext = if Dir { "" } else { ".txt" };
	let mut Name = format!("{Base}{Ext}");
	let mut N = 2;
	while Names.contains_key(&Name.to_uppercase()) {
		Name = format!("{Base} ({N}){Ext}");
		N += 1;
	}
	Name

}

fn case_only(Old: &str, New: &str) -> bool {
	Old != New && Old.to_uppercase() == New.to_uppercase()
}

fn temporary_name(Id: u128) -> String {
	format!("fw-rename-{Id:032x}")
}

fn rename_steps(Old: &str, New: &str, Temp: Option<&str>, mut MoveOne: impl FnMut(&str, &str) -> Result<bool>) -> Result<bool> {

	let Some(Temp) = Temp else { return MoveOne(Old, New) };
	let Incomplete = || format!("{} {Temp}", t!("Yeniden adlandırma tamamlanamadı. Geçici adı kontrol edin."));
	match MoveOne(Old, Temp) {
		Ok(true) => {}
		Ok(false) => return Ok(false),
		Err(E) => bail!("{} {E}", Incomplete()),
	}
	match MoveOne(Temp, New) {
		Ok(true) => Ok(true),
		Ok(false) => bail!("{}", Incomplete()),
		Err(E) => bail!("{} {E}", Incomplete()),
	}

}

fn check_source(Names: &HashMap<String, String>, Name: &str, Dir: bool, Info: Option<Info>) -> Result<()> {

	ensure!(Names.get(&Name.to_uppercase()).is_some_and(|s| s == Name)
		&& Info.is_some_and(|i| i.dir == Dir), "{}", t!("Öğe değişmiş veya adı birden fazla öğede kullanılıyor. Klasörü yenileyin."));
	Ok(())

}

fn check_free(Names: &HashMap<String, String>, Name: &str, Info: Option<Info>) -> Result<()> {

	ensure!(!Names.contains_key(&Name.to_uppercase()) && Info.is_none(), "{}", t!("Bu adda bir öğe zaten var. Başka bir ad deneyin."));
	Ok(())

}

impl Session {
	fn change(&self, Folder: &CloudPath, Tracker: &Tracker, Request: Request<'_>) -> Result<bool> {

		MANAGER.lock().authorize(self.client.generation, Folder).map_err(message)?;
		self.submit(Request, Tracker, |Stats| {
			let (Done, Total) = progress(0, Stats, Some(0)).unwrap_or_default();
			Tracker.bytes.set(Done, Total);
		})

	}
}

fn delete_items(
	Folder: &CloudPath, Items: Vec<(String, bool)>, Names: &HashMap<String, String>, Tracker: &Tracker,
	mut Inspect: impl FnMut(&Endpoint) -> Result<Option<Info>>,
	mut Submit: impl FnMut(&Change, u32, u32) -> Result<bool>,
) -> Result<bool> {

	let Count = Items.len() as u32;
	for (I, (Name, Dir)) in Items.into_iter().enumerate() {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		let Change = Change::child(Folder, &Name, if Dir { Method::Purge } else { Method::DeleteFile })?;
		let Item = Endpoint::Cloud(Change.item.clone());
		(Tracker.on_progress)(Count, I as u32, Some(Name.clone()));
		let _guard = Active::reserve(&Item, &Item, true)?;
		check_source(Names, &Name, Dir, Inspect(&Item)?)?;
		if Tracker.cancel.load(Ordering::Relaxed) || !Submit(&Change, Count, I as u32)? { return Ok(false); }
		(Tracker.on_progress)(Count, I as u32 + 1, None);
	}
	Ok(true)

}

fn deleted(Stats: &Value) -> u64 {
	Stats["deletes"].as_u64().unwrap_or(0).saturating_add(Stats["deletedDirs"].as_u64().unwrap_or(0))
}

pub(crate) fn run(
	Generation: u64, Folder: CloudPath, Edit: Edit, Tracker: &Tracker, Selected: &mut Option<String>,
) -> Result<bool> {

	if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
	let Parent = Endpoint::Cloud(Folder.clone());
	let session = Session::open(Generation, &[], &Parent)?;
	let Names = session.names(&Parent)?;
	match Edit {
		Edit::Create { base: Base, dir: Dir } => {
			let Name = new_name(&Names, &Base, Dir);
			let Dst = Parent.child(&Name)?;
			(Tracker.on_progress)(1, 0, Some(Name.clone()));
			let _guard = Active::reserve(&Dst, &Dst, true)?;
			check_free(&Names, &Name, session.inspect(&Dst)?)?;
			let Done = if Dir {
				session.change(&Folder, Tracker, Request::Change(&Change::child(&Folder, &Name, Method::Mkdir)?))?
			} else {
				let Tmp = EmptyFile::create()?;
				let Job = Job { src: Endpoint::parse(&Tmp.0)?, dst: Dst, kind: Transfer::Copy, dir: Dir, size: Some(0), replace: false };
				session.change(&Folder, Tracker, Request::Submit(&Job))?
			};
			if !Done { return Ok(false); }
			*Selected = Some(Name);
		}
		Edit::Rename { old: Old, new: New, dir: Dir } => {
			let Src = Parent.child(&Old)?;
			let Dst = Parent.child(&New)?;
			(Tracker.on_progress)(1, 0, Some(Old.clone()));
			let Temp = if case_only(&Old, &New) {
				Some(temporary_name(random_id().ok_or_else(|| anyhow!(t!("Yeniden adlandırılamadı")))?))
			} else { None };
			let First = match &Temp { Some(N) => Parent.child(N)?, None => Dst };
			let _guard = Active::reserve(&Src, &First, true)?;
			let mut CurrentNames = Names;
			let Done = rename_steps(&Old, &New, Temp.as_deref(), |From, To| {
				if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
				if From != Old.as_str() {
					CurrentNames = session.names(&Parent)?;
					Tracker.bytes.set(0, 0);
					(Tracker.on_progress)(1, 0, Some(From.to_owned()));
				}
				let Src = Parent.child(From)?;
				let Dst = Parent.child(To)?;
				if Dir {
					let Path = Folder.child(From).ok_or_else(unsafe_path)?;
					tree_size(&session.call(Request::Tree(&Path)).map_err(message)?, false)?;
				}
				check_source(&CurrentNames, From, Dir, session.inspect(&Src)?)?;
				check_free(&CurrentNames, To, session.inspect(&Dst)?)?;
				let Job = Job { src: Src, dst: Dst, kind: Transfer::Move, dir: Dir, size: None, replace: false };
				if !session.change(&Folder, Tracker, Request::Submit(&Job))? { return Ok(false); }
				if Dir {
					ensure!(session.inspect(&Job.src).map_err(|_| lost())?.is_none(),
						"{}", t!("Klasörün adı tam olarak değiştirilemedi. Eski klasör hâlâ var."));
					if !session.inspect(&Job.dst).map_err(|_| lost())?.is_some_and(|I| I.dir) { return Err(lost()); }
				}
				Ok(true)
			})?;
			if !Done { return Ok(false); }
			*Selected = Some(New);
		}
		Edit::Delete(Items) => {
			return delete_items(&Folder, Items, &Names, Tracker, |Item| session.inspect(Item), |Change, Count, I| {
				MANAGER.lock().authorize(Generation, &Folder).map_err(message)?;
				session.submit(Request::Change(Change), Tracker, |Stats| {
					let N = deleted(Stats);
					if N > 0 {
						let Label = format!("{} — {} {N}", Change.item.name(), t!("Silinen öğe sayısı"));
						(Tracker.on_progress)(Count, I, Some(Label));
					}
				})
			});
		}
	}
	(Tracker.on_progress)(1, 1, None);
	Ok(true)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn info(Dir: bool) -> Option<Info> {
		Some(Info { dir: Dir, size: None, time: None })
	}

	#[test]
	fn changes_only_address_one_child_and_never_purge_a_root() {

		let Root = CloudPath::root("Work").unwrap();
		for Bad in ["", ".", "..", "/a", "b/..", "a\\b", "x\ny"] {
			assert!(Change::child(&Root, Bad, Method::Purge).is_err());
		}
		let Folder = Root.child("İzmir").unwrap();
		for (Verb, Method) in [(Method::Mkdir, "operations/mkdir"), (Method::Purge, "operations/purge"),
			(Method::DeleteFile, "operations/deletefile")] {
			let Change = Change::child(&Folder, "May", Verb).unwrap();
			let (Call, Args, _) = Request::Change(&Change).parts();
			assert_eq!(Call, Method);
			assert_eq!(Args, json!({"fs":"Work:", "remote":"İzmir/May", "_async":true}));
		}

	}

	#[test]
	fn only_a_spelling_change_uses_a_temporary_sibling() {

		assert!(case_only("photo.jpg", "Photo.jpg"));
		assert!(case_only("ışık", "IŞIK"));
		assert!(!case_only("a", "a"));
		assert!(!case_only("a", "b"));
		let Temp = temporary_name(1);
		assert!(valid_leaf(&Temp));
		assert_eq!(Temp, "fw-rename-00000000000000000000000000000001");
		assert_ne!(Temp, temporary_name(2));
		let mut Calls = Vec::new();
		assert!(rename_steps("photo.jpg", "Photo.jpg", Some(&Temp), |from, to| {
			Calls.push((from.to_owned(), to.to_owned()));
			Ok(true)
		}).unwrap());
		assert_eq!(Calls, [("photo.jpg".into(), Temp.clone()), (Temp, "Photo.jpg".into())]);

	}

	#[test]
	fn a_failed_or_cancelled_second_move_gives_the_temporary_name() {

		let Temp = temporary_name(27);
		for Cancelled in [false, true] {
			let mut Calls = 0;
			let Result = rename_steps("may", "May", Some(&Temp), |_, _| {
				Calls += 1;
				if Calls == 1 { Ok(true) } else if Cancelled { Ok(false) } else { Err(lost()) }
			});
			assert_eq!(Calls, 2);
			assert!(Result.unwrap_err().to_string().contains(&Temp));
		}

	}

	#[test]
	fn new_names_and_renames_need_both_a_free_listing_and_a_missing_stat() {

		let Names = HashMap::from([
			("NEW.TXT".into(), "new.txt".into()), ("NEW (2).TXT".into(), "New (2).txt".into()),
			("NEW".into(), "new".into()), ("AMBIGUOUS".into(), String::new()),
		]);
		assert_eq!(new_name(&Names, "New", false), "New (3).txt");
		assert_eq!(new_name(&Names, "New", true), "New (2)");
		assert!(check_free(&Names, "New", None).is_err());
		assert!(check_free(&Names, "Free", info(false)).is_err());
		assert!(check_free(&Names, "Free", info(true)).is_err());
		assert!(check_free(&Names, "Free", None).is_ok());
		assert!(check_source(&Names, "ambiguous", true, info(true)).is_err());
		assert!(check_source(&Names, "new", false, None).is_err());
		assert!(check_source(&Names, "new", false, info(true)).is_err());

	}

	#[test]
	fn a_changed_type_stops_deletion_before_submission() {

		let Parent = CloudPath::root("changed").unwrap();
		let Names = HashMap::from([("FILE".into(), "file".into())]);
		let Tracker = Tracker::new(Box::new(|_, _, _| {}), Arc::default());
		let Result = delete_items(&Parent, vec![("file".into(), false)], &Names, &Tracker,
			|_| Ok(info(true)), |_, _, _| panic!("must not purge a replacement directory"));
		assert!(Result.is_err());

	}

	#[test]
	fn cancel_during_a_purge_leaves_later_items_alone() {

		let Parent = CloudPath::root("batch").unwrap();
		let Names = HashMap::from([("A".into(), "a".into()), ("B".into(), "b".into()), ("C".into(), "c".into())]);
		let Items = vec![("a".into(), false), ("b".into(), true), ("c".into(), false)];
		let Tracker = Tracker::new(Box::new(|_, _, _| {}), Arc::default());
		let mut Calls = Vec::new();
		let Result = delete_items(&Parent, Items, &Names, &Tracker,
			|Item| Ok(info(Item.name()? == "b")), |Change, Count, I| {
				assert_eq!(Count, 3);
				assert_eq!(I as usize, Calls.len());
				Calls.push(Change.parts().0);
				Ok(I == 0)
			});
		assert!(!Result.unwrap());
		assert_eq!(Calls, ["operations/deletefile", "operations/purge"]);
		assert_eq!(deleted(&json!({"deletes": 7, "deletedDirs": 2, "bytes": 500})), 9);
		assert_eq!(deleted(&json!({})), 0);
		assert_eq!(deleted(&json!({"deletes":u64::MAX, "deletedDirs":1})), u64::MAX);

	}
}
