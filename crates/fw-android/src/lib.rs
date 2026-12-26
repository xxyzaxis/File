use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use fw_archive::{CompressOptions, Format, Options, PasswordError};
use jni::JNIEnv;
use jni::objects::{JClass, JObjectArray, JString};
use jni::sys::{jint, jobjectArray, jstring};

static DONE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);

fn text(Env: &mut JNIEnv, Value: &JString) -> String {
	if Value.is_null() { String::new() } else { Env.get_string(Value).map(Into::into).unwrap_or_default() }
}

fn texts(Env: &mut JNIEnv, Values: &JObjectArray) -> Vec<String> {

	let Count = Env.get_array_length(Values).unwrap_or(0);
	(0..Count).filter_map(|Index| {
		let Item = JString::from(Env.get_object_array_element(Values, Index).ok()?);
		let Value = text(Env, &Item);
		let _ = Env.delete_local_ref(Item);
		Some(Value)
	}).collect()

}

fn options(Password: String, Only: Vec<String>) -> Options {
	Options { password: Some(Password).filter(|Value| !Value.is_empty()), only: Only, ..Default::default() }
}

fn problem(Error: &anyhow::Error) -> String {

	if Error.downcast_ref::<fw_archive::Cancelled>().is_some() {
		return "!cancelled".into();
	}
	match Error.downcast_ref::<PasswordError>() {
		Some(PasswordError::Required) => "!password".into(),
		Some(PasswordError::Wrong) => "!wrong".into(),
		None => "!failed".into(),
	}

}


fn guarded(Work: impl FnOnce() -> String) -> String {

	DONE.store(0, Ordering::Relaxed);
	TOTAL.store(0, Ordering::Relaxed);
	STOP.store(false, Ordering::Relaxed);
	std::panic::catch_unwind(std::panic::AssertUnwindSafe(Work)).unwrap_or_else(|_| "!failed".into())

}

fn report(Progress: fw_archive::Progress) {
	DONE.store(Progress.done_bytes, Ordering::Relaxed);
	TOTAL.store(Progress.total_bytes, Ordering::Relaxed);
}

pub fn list(Archive: String, Password: String) -> Result<Vec<String>, String> {

	let Entries = fw_archive::list_with(&PathBuf::from(Archive), &options(Password, Vec::new())).map_err(|Error| problem(&Error))?;
	Ok(Entries.into_iter().map(|Entry| {
		format!("{}\t{}\t{}\t{}", if Entry.is_dir { "d" } else { "f" }, Entry.size, Entry.modified_ms, Entry.path.replace('\\', "/"))
	}).collect())

}

pub fn extract(Archive: String, Into: String, Password: String, Only: Vec<String>) -> String {
	guarded(|| {
		let Result = fw_archive::extract_smart_with(&PathBuf::from(Archive), &PathBuf::from(Into), &options(Password, Only), &mut report, &|| STOP.load(Ordering::Relaxed));
		match Result {
			Ok((_, Place)) => Place.to_string_lossy().into_owned(),
			Err(Error) => problem(&Error),
		}
	})
}

pub fn compress(Sources: Vec<String>, Archive: String, Kind: i32, Password: String) -> String {

	let Format = match Kind {
		1 => Format::SevenZ,
		2 => Format::TarZst,
		_ => Format::Zip,
	};
	let Sources: Vec<PathBuf> = Sources.into_iter().map(PathBuf::from).collect();
	let Options = CompressOptions { password: Some(Password).filter(|Value| !Value.is_empty()), ..Default::default() };
	guarded(|| {
		match fw_archive::compress_with(&Sources, &PathBuf::from(Archive), Format, 5, &Options, &mut report, &|| STOP.load(Ordering::Relaxed)) {
			Ok(Stats) => Stats.path.to_string_lossy().into_owned(),
			Err(Error) => problem(&Error),
		}
	})

}

fn answer(Env: &mut JNIEnv, Value: String) -> jstring {
	Env.new_string(Value).map(|Text| Text.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_foldwick_Engine_list<'l>(mut Env: JNIEnv<'l>, _: JClass<'l>, Archive: JString<'l>, Password: JString<'l>) -> jobjectArray {

	let (Archive, Password) = (text(&mut Env, &Archive), text(&mut Env, &Password));
	let Lines = std::panic::catch_unwind(|| list(Archive, Password)).unwrap_or_else(|_| Err("!failed".into())).unwrap_or_else(|Problem| vec![Problem]);
	let Ok(Empty) = Env.new_string("") else { return std::ptr::null_mut() };
	let Ok(Array) = Env.new_object_array(Lines.len() as i32, "java/lang/String", &Empty) else { return std::ptr::null_mut() };
	for (Index, Line) in Lines.iter().enumerate() {
		let Ok(Item) = Env.new_string(Line) else { continue };
		let _ = Env.set_object_array_element(&Array, Index as i32, &Item);
		let _ = Env.delete_local_ref(Item);
	}
	Array.into_raw()

}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_foldwick_Engine_extract<'l>(mut Env: JNIEnv<'l>, _: JClass<'l>, Archive: JString<'l>, Into: JString<'l>, Password: JString<'l>, Only: JObjectArray<'l>) -> jstring {

	let (Archive, Into, Password, Only) = (text(&mut Env, &Archive), text(&mut Env, &Into), text(&mut Env, &Password), texts(&mut Env, &Only));
	let Result = extract(Archive, Into, Password, Only);
	answer(&mut Env, Result)

}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_foldwick_Engine_compress<'l>(mut Env: JNIEnv<'l>, _: JClass<'l>, Sources: JObjectArray<'l>, Archive: JString<'l>, Kind: jint, Password: JString<'l>) -> jstring {

	let (Sources, Archive, Password) = (texts(&mut Env, &Sources), text(&mut Env, &Archive), text(&mut Env, &Password));
	let Result = compress(Sources, Archive, Kind, Password);
	answer(&mut Env, Result)

}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_foldwick_Engine_percent(_: JNIEnv, _: JClass) -> jint {

	let Total = TOTAL.load(Ordering::Relaxed);
	if Total == 0 { 0 } else { (DONE.load(Ordering::Relaxed).min(Total) * 100 / Total) as jint }

}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_foldwick_Engine_cancel(_: JNIEnv, _: JClass) {
	STOP.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
	#[test]
	fn an_archive_goes_there_and_back() {

		let Base = std::env::temp_dir().join(format!("fw-android-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(Base.join("in")).unwrap();
		std::fs::write(Base.join("in/a.txt"), "hello").unwrap();
		let At = |Name: &str| Base.join(Name).to_string_lossy().into_owned();
		for (Kind, Name) in [(0, "a.zip"), (1, "a.7z"), (2, "a.tar.zst")] {
			let Password = if Kind == 2 { "" } else { "secret" };
			let Made = super::compress(vec![At("in")], At(Name), Kind, Password.into());
			assert!(!Made.starts_with('!'), "{Name}: {Made}");
			assert!(super::list(Made.clone(), Password.into()).unwrap().iter().any(|Line| Line.ends_with("in/a.txt")));
			if Kind != 2 {
				assert_eq!(super::extract(Made.clone(), At("no"), String::new(), vec![]), "!password");
				assert_eq!(super::extract(Made.clone(), At("no"), "bad".into(), vec![]), "!wrong");
			}
			let Out = super::extract(Made, At(&format!("out{Kind}")), Password.into(), vec![]);
			assert_eq!(std::fs::read_to_string(PathOf(&Out)).unwrap(), "hello", "{Out}");
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	fn PathOf(Out: &str) -> std::path::PathBuf {
		let Place = std::path::PathBuf::from(Out);
		[Place.join("a.txt"), Place.join("in/a.txt")].into_iter().find(|Path| Path.is_file()).unwrap_or(Place)
	}
}
