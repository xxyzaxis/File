use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
#[cfg(windows)]
use windows::Win32::Foundation::ERROR_SUCCESS;
#[cfg(windows)]
use windows::Win32::System::Registry::{
	HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_SAM_FLAGS, RegCloseKey,
	RegOpenKeyExW, RegQueryValueExW,
};
#[cfg(windows)]
use windows::core::PCWSTR;

use super::{Cancelled, CompressCtx, CompressStats, Progress, collect};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn reg_string(Subkey: &str, Value: Option<&str>, View: REG_SAM_FLAGS) -> Option<String> {
	unsafe {
		let Sub = wide(Subkey);
		let mut Key = HKEY::default();
		if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(Sub.as_ptr()), None, KEY_QUERY_VALUE | View, &mut Key)
			!= ERROR_SUCCESS
		{
			return None;
		}
		let Name = Value.map(wide);
		let NamePtr = Name.as_ref().map(|N| PCWSTR(N.as_ptr())).unwrap_or(PCWSTR::null());
		let mut Size = 0u32;
		let mut Out = None;
		if RegQueryValueExW(Key, NamePtr, None, None, None, Some(&mut Size)) == ERROR_SUCCESS && Size >= 2 {
			let mut Buf = vec![0u16; Size as usize / 2 + 1];
			let mut Got = Size;
			if RegQueryValueExW(Key, NamePtr, None, None, Some(Buf.as_mut_ptr().cast()), Some(&mut Got))
				== ERROR_SUCCESS
			{
				let N = (Got as usize / 2).min(Buf.len());
				let S = String::from_utf16_lossy(&Buf[..N]);
				let S = S.trim_end_matches('\0').trim().trim_matches('"').to_string();
				if !S.is_empty() {
					Out = Some(S);
				}
			}
		}
		let _ = RegCloseKey(Key);
		Out
	}
}

#[cfg(windows)]
fn candidates() -> Vec<PathBuf> {

	let mut Dirs: Vec<PathBuf> = Vec::new();
	let mut PushExe = |Exe: Option<String>| {
		if let Some(P) = Exe.and_then(|E| Path::new(&E).parent().map(Path::to_path_buf)) {
			Dirs.push(P);
		}
	};
	for View in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
		PushExe(reg_string(r"SOFTWARE\WinRAR", Some("exe64"), View));
		PushExe(reg_string(r"SOFTWARE\WinRAR", Some("exe32"), View));
		PushExe(reg_string(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe", None, View));
	}
	for Var in ["ProgramFiles", "ProgramFiles(x86)"] {
		if let Some(Pf) = std::env::var_os(Var) {
			Dirs.push(Path::new(&Pf).join("WinRAR"));
		}
	}
	Dirs.into_iter().map(|D| D.join("Rar.exe")).collect()

}

#[cfg(not(windows))]
fn candidates() -> Vec<PathBuf> {

	let mut Dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|P| std::env::split_paths(&P).collect()).unwrap_or_default();
	for D in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/local/rar", "/opt/local/bin"] {
		Dirs.push(PathBuf::from(D));
	}
	if let Some(Home) = std::env::var_os("HOME") {
		Dirs.push(Path::new(&Home).join("bin"));
	}
	Dirs.into_iter().map(|D| D.join("rar")).collect()

}

pub fn rar_exe() -> Option<PathBuf> {
	candidates().into_iter().find(|P| P.is_file())
}

fn method(Level: u32) -> u32 {
	Level.min(9).div_ceil(2)
}

fn rar_args(Sources: &[PathBuf], Dest: &Path, Level: u32, Password: Option<&str>) -> Vec<OsString> {

	let mut A: Vec<OsString> = ["a", "-ep1", "-r", "-idcdn", "-y"].iter().map(OsString::from).collect();
	A.push(format!("-m{}", method(Level)).into());
	if let Some(Pw) = Password.filter(|P| !P.is_empty()) {
		A.push(format!("-hp{Pw}").into());
	}
	A.push("--".into());
	A.push(Dest.as_os_str().to_owned());
	A.extend(Sources.iter().map(|S| S.as_os_str().to_owned()));
	A

}

fn exit_message(Code: i32) -> &'static str {
	match Code {
		2 => crate::tr::tr("RAR oluşturulamadı (ölümcül hata)"),
		3 => crate::tr::tr("RAR oluşturulamadı (CRC hatası)"),
		4 => crate::tr::tr("RAR arşivi kilitli"),
		5 => crate::tr::tr("RAR dosyasına yazılamadı (disk dolu olabilir)"),
		6 => crate::tr::tr("Kaynak dosya açılamadı"),
		7 => crate::tr::tr("RAR komut satırı hatası"),
		8 => crate::tr::tr("RAR için yeterli bellek yok"),
		9 => crate::tr::tr("RAR dosyası oluşturulamadı"),
		10 => crate::tr::tr("Eklenecek dosya bulunamadı"),
		11 => crate::tr::tr("RAR parolası yanlış"),
		255 => crate::tr::tr("İşlem kullanıcı tarafından durduruldu"),
		_ => crate::tr::tr("RAR oluşturulamadı"),
	}
}

pub fn compress_rar(
	Sources: &[PathBuf],
	Dest: &Path,
	Level: u32,
	Password: Option<&str>,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<CompressStats> {

	let Exe = rar_exe().context(crate::tr::tr("WinRAR bulunamadı"))?;
	run_rar(&Exe, Sources, Dest, Level, Password, progress, cancelled)

}

fn progress_done(Percent: Option<u64>, ArchiveLen: u64, Total: u64, Previous: u64) -> u64 {

	if Total == 0 {
		return 0;
	}
	let Done = Percent.map_or(ArchiveLen, |P| (Total as u128 * P as u128 / 100) as u64);
	Done.min(Total - 1).max(Previous)

}

fn percent_at_end(Out: &[u8]) -> Option<u64> {

	let [.., 8, A, B, C, b'%'] = Out else { return None };
	std::str::from_utf8(&[*A, *B, *C]).ok()?.trim().parse().ok().filter(|P| *P <= 100)

}

fn read_percents(Out: impl Read, Percents: mpsc::Sender<u64>) {

	let mut Out = BufReader::new(Out);
	let mut Buf = Vec::new();
	while Out.read_until(b'%', &mut Buf).is_ok_and(|N| N > 0) {
		if let Some(P) = percent_at_end(&Buf) {
			let _ = Percents.send(P);
		}
		Buf.clear();
	}

}

fn run_rar(
	Exe: &Path,
	Sources: &[PathBuf],
	Dest: &Path,
	Level: u32,
	Password: Option<&str>,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<CompressStats> {

	if Sources.is_empty() {
		bail!(crate::tr::tr("Eklenecek öğe yok"));
	}
	if Dest.exists() {
		bail!("Dosya zaten var");
	}
	let Items = collect(Sources, &[Dest.to_path_buf()])?;
	let Total: u64 = Items.iter().map(|I| I.size).sum();
	let mut Ctx = CompressCtx {
		progress,
		cancelled,
		done: 0,
		total: Total,
		last_emit: 0,
		was_cancelled: false,
		current: Dest.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
	};
	Ctx.emit(true);

	let mut Cmd = Command::new(Exe);
	Cmd.args(rar_args(Sources, Dest, Level, Password)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
	#[cfg(windows)]
	Cmd.creation_flags(CREATE_NO_WINDOW);
	let mut Child = Cmd
		.spawn()
		.context(crate::tr::tr("Rar.exe başlatılamadı"))?;
	let (Tx, Percents) = mpsc::channel();
	if let Some(Out) = Child.stdout.take() {
		std::thread::spawn(move || read_percents(Out, Tx));
	}
	let mut Percent = None;
	let Status = loop {
		if cancelled() {
			let _ = Child.kill();
			let _ = Child.wait();
			let _ = std::fs::remove_file(Dest);
			return Err(Cancelled.into());
		}
		match Child.try_wait() {
			Ok(Some(S)) => break S,
			Ok(None) => {
				Percent = Percents.try_iter().last().or(Percent);
				let ArchiveLen = std::fs::metadata(Dest).map_or(0, |M| M.len());
				Ctx.done = progress_done(Percent, ArchiveLen, Total, Ctx.done);
				Ctx.emit(false);
				std::thread::sleep(Duration::from_millis(100));
			}
			Err(E) => {
				let _ = Child.kill();
				let _ = std::fs::remove_file(Dest);
				return Err(anyhow::Error::new(E).context("Rar.exe izlenemedi"));
			}
		}
	};
	let Code = Status.code().unwrap_or(-1);
	if Code != 0 && Code != 1 {
		let _ = std::fs::remove_file(Dest);
		bail!("{} (kod {Code})", exit_message(Code));
	}
	Ctx.done = Total;
	Ctx.emit(true);
	Ok(CompressStats {
		path: Dest.to_path_buf(),
		files: Items.iter().filter(|I| !I.is_dir).count() as u64,
		dirs: Items.iter().filter(|I| I.is_dir).count() as u64,
		bytes: Total,
		archive_bytes: std::fs::metadata(Dest).map(|M| M.len()).unwrap_or(0),
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn args_are_separate_items() {

		let A = rar_args(&[PathBuf::from(r"C:\a b\x.txt"), PathBuf::from(r"C:\d")], Path::new(r"C:\o\o.rar"), 5, Some("p w"));
		let S: Vec<String> = A.iter().map(|X| X.to_string_lossy().into_owned()).collect();
		assert_eq!(
			S,
			["a", "-ep1", "-r", "-idcdn", "-y", "-m3", "-hpp w", "--", r"C:\o\o.rar", r"C:\a b\x.txt", r"C:\d"]
		);
		let S: Vec<String> =
			rar_args(&[PathBuf::from("x")], Path::new("o.rar"), 0, None).iter().map(|X| X.to_string_lossy().into_owned()).collect();
		assert!(S.contains(&"-m0".to_string()) && !S.iter().any(|X| X.starts_with("-hp")));
		assert_eq!(method(9), 5);
		assert_eq!(method(99), 5);
		assert_eq!(method(1), 1);
		assert_eq!(method(0), 0);

	}

	#[test]
	fn progress_follows_the_percentage_without_claiming_the_end() {

		assert_eq!(progress_done(Some(40), 7, 1000, 0), 400, "not the archive's size (issue 5106)");
		assert_eq!(progress_done(Some(100), 7, 1000, 400), 999, "the child has not finished yet");
		assert_eq!(progress_done(Some(30), 7, 1000, 400), 400, "the reading never steps back");
		assert_eq!(progress_done(Some(50), 0, u64::MAX, 0), u64::MAX / 2);
		assert_eq!(progress_done(None, 400, 1000, 0), 400, "without a percentage, the archive's size");
		assert_eq!(progress_done(None, 1500, 1000, 400), 999, "headers can push the archive past the total");
		assert_eq!(progress_done(Some(50), 10, 0, 0), 0);

	}

	#[test]
	fn percentages_are_read_from_the_output_and_not_from_names() {

		let (Tx, Rx) = mpsc::channel();
		let Out = b"\r\nCreating archive C:\\o\\a 50%.rar\r\n\x08\x08\x08\x08  0%\x08\x08\x08\x08 42%\x08\x08\x08\x08100%\r\n";
		read_percents(&Out[..], Tx);
		assert_eq!(Rx.iter().collect::<Vec<_>>(), [0, 42, 100]);

	}

	#[test]
	fn rar_exe_is_graceful() {
		if let Some(P) = rar_exe() {
			assert!(P.is_file());
		}
	}

	fn scratch(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-rar-{Tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn existing_dest_is_refused() {

		let D = scratch("exists");
		let Dest = D.join("x.rar");
		std::fs::write(&Dest, b"x").unwrap();
		let Src = D.join("s.txt");
		std::fs::write(&Src, b"s").unwrap();
		let E = run_rar(Path::new("nonexistent-rar.exe"), &[Src], &Dest, 3, None, &mut |_| {}, &|| false).unwrap_err();
		assert!(format!("{E:#}").contains("Dosya zaten var"));
		assert_eq!(std::fs::read(&Dest).unwrap(), b"x");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn missing_exe_gives_error_and_no_output() {

		let D = scratch("noexe");
		let Src = D.join("s.txt");
		std::fs::write(&Src, b"s").unwrap();
		let Dest = D.join("y.rar");
		assert!(run_rar(Path::new("nonexistent-rar.exe"), &[Src], &Dest, 3, None, &mut |_| {}, &|| false).is_err());
		assert!(!Dest.exists());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	#[ignore]
	fn real_rar_progress_goes_with_the_work() {

		let Some(_) = rar_exe() else { return };
		let D = scratch("percent 50%");
		std::fs::create_dir_all(D.join("p")).unwrap();
		for I in 0..5000 {
			std::fs::write(D.join("p").join(format!("{I}.txt")), format!("line {I} of a text\r\n").repeat(400)).unwrap();
		}
		let Dest = D.join("o 50%.rar");
		let mut Seen = Vec::new();
		let St = compress_rar(&[D.join("p")], &Dest, 5, None, &mut |P| Seen.push(P.done_bytes * 100 / P.total_bytes), &|| false).unwrap();
		println!("archive is {}% of the files, progress {Seen:?}", St.archive_bytes * 100 / St.bytes);
		assert!(St.archive_bytes < St.bytes / 10);
		assert!(Seen.is_sorted());
		assert!(Seen.iter().any(|P| (30..70).contains(P)), "{Seen:?}");
		assert!(Seen[Seen.len() - 2] >= 80, "{Seen:?}");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	#[ignore]
	fn real_rar_roundtrip() {

		let Some(_) = rar_exe() else { return };
		let D = scratch("real");
		std::fs::create_dir_all(D.join("p")).unwrap();
		std::fs::write(D.join("p/a.txt"), b"merhaba").unwrap();
		let Dest = D.join("o.rar");
		let St = compress_rar(&[D.join("p")], &Dest, 5, Some("pw"), &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.files, 1);
		let L = crate::list_with(&Dest, &crate::Options { password: Some("pw".into()), ..Default::default() }).unwrap();
		assert!(L.iter().any(|e| e.path.ends_with("a.txt")));
		let _ = std::fs::remove_dir_all(&D);

	}
}
