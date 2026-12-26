use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::{
	COPY_FILE_FAIL_IF_EXISTS, COPYFILE2_EXTENDED_PARAMETERS, COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION, COPYFILE2_PROGRESS_CONTINUE,
	CopyFile2, CopyFileExW,
};
use windows::core::PCWSTR;

fn wide(P: &Path) -> Vec<u16> {

	use std::os::windows::ffi::OsStrExt;
	P.as_os_str().encode_wide().chain([0]).collect()

}

fn list(Dir: &Path, Base: &Path, Files: &mut Vec<PathBuf>, Dirs: &mut Vec<PathBuf>) {
	for e in std::fs::read_dir(Dir).unwrap().flatten() {
		let P = e.path();
		if e.file_type().unwrap().is_dir() {
			Dirs.push(P.strip_prefix(Base).unwrap().to_path_buf());
			list(&P, Base, Files, Dirs);
		} else {
			Files.push(P.strip_prefix(Base).unwrap().to_path_buf());
		}
	}
}

unsafe extern "system" fn nothing(_: *const COPYFILE2_MESSAGE, _: *const core::ffi::c_void) -> COPYFILE2_MESSAGE_ACTION {
	COPYFILE2_PROGRESS_CONTINUE
}

fn bare(Src: &Path, Dst: &Path, Files: &[PathBuf], Dirs: &[PathBuf], Hold: bool, Callback: bool, Ex: bool) {
	bare_with(Src, Dst, Files, Dirs, Hold, Callback, Ex, false)
}

fn bare_with(Src: &Path, Dst: &Path, Files: &[PathBuf], Dirs: &[PathBuf], Hold: bool, Callback: bool, Ex: bool, Own: bool) {

	for D in Dirs {
		std::fs::create_dir_all(Dst.join(D)).unwrap();
	}
	let Next = AtomicUsize::new(0);
	std::thread::scope(|S| {
		for _ in 0..std::env::var("THREADS").ok().and_then(|V| V.parse().ok()).unwrap_or(16usize) {
			S.spawn(|| {
				loop {
					let I = Next.fetch_add(1, Ordering::Relaxed);
					let Some(F) = Files.get(I) else { return };
					let (A, B) = (Src.join(F), Dst.join(F));
					let _held = Hold.then(|| {
						use std::os::windows::fs::OpenOptionsExt;
						std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&A).ok()
					});
					if Own {
						use std::io::Write;
						let Steps: u8 = std::env::var("OWN_STEPS").ok().and_then(|V| V.parse().ok()).unwrap_or(2);
						let Data = std::fs::read(&A).unwrap();
						let Meta = std::fs::metadata(&A).unwrap();
						if std::env::var_os("OWN_NOBUF").is_some() {
							use std::os::windows::fs::OpenOptionsExt;
							let mut F = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(0x2000_0000).open(&B).unwrap();
							let Padded = Data.len().div_ceil(4096) * 4096;
							let mut Raw = vec![0u8; Padded + 4096];
							let Off = Raw.as_ptr().align_offset(4096);
							Raw[Off..Off + Data.len()].copy_from_slice(&Data);
							if Padded > 0 {
								F.write_all(&Raw[Off..Off + Padded]).unwrap();
							}
							drop(F);
							if Padded != Data.len() {
								let G = std::fs::OpenOptions::new().write(true).open(&B).unwrap();
								G.set_len(Data.len() as u64).unwrap();
							}
							let G = std::fs::OpenOptions::new().write(true).open(&B).unwrap();
							let _ = G.set_times(std::fs::FileTimes::new().set_modified(Meta.modified().unwrap()).set_accessed(Meta.accessed().unwrap()));
							continue;
						}
						let mut F = std::fs::OpenOptions::new().write(true).create_new(true).open(&B).unwrap();
						if std::env::var_os("OWN_PRESIZE").is_some() {
							F.set_len(Data.len() as u64).unwrap();
						}
						if Steps >= 1 {
							F.write_all(&Data).unwrap();
						}
						if Steps >= 2 {
							let _ = F.set_times(std::fs::FileTimes::new().set_modified(Meta.modified().unwrap()).set_accessed(Meta.accessed().unwrap()));
						}
						continue;
					}
					let (Wa, Wb) = (wide(&A), wide(&B));
					unsafe {
						if Ex {
							let _ = CopyFileExW(PCWSTR(Wa.as_ptr()), PCWSTR(Wb.as_ptr()), None, None, None, COPY_FILE_FAIL_IF_EXISTS);
						} else {
							let Params = COPYFILE2_EXTENDED_PARAMETERS {
								dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
								dwCopyFlags: windows::Win32::Storage::FileSystem::COPYFILE_FLAGS(COPY_FILE_FAIL_IF_EXISTS.0),
								pfCancel: std::ptr::null_mut(),
								pProgressRoutine: if Callback { Some(nothing) } else { None },
								pvCallbackContext: std::ptr::null_mut(),
							};
							let _ = CopyFile2(PCWSTR(Wa.as_ptr()), PCWSTR(Wb.as_ptr()), Some(&Params));
						}
					}
				}
			});
		}
	});

}

fn main() {

	fw_win::shell::ensure_com();
	let Drive = std::env::args().nth(1).unwrap_or("E:".into());
	let Runs: usize = std::env::args().nth(2).and_then(|S| S.parse().ok()).unwrap_or(3);
	let Src = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(r"fw-bench-copy\src\small");
	assert!(Src.is_dir(), "run copy_bench once first: {} is missing", Src.display());
	let Root = if Drive.eq_ignore_ascii_case("C:") { PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(r"fw-bench-copy\dst") } else { PathBuf::from(format!(r"{Drive}\fw-bench-copy-dst")) };
	let (mut Files, mut Dirs) = (Vec::new(), Vec::new());
	list(&Src, &Src, &mut Files, &mut Dirs);
	println!("{} files, {} folders, to {}", Files.len(), Dirs.len(), Root.display());

	let Variants: Vec<&str> = std::env::args().nth(3).map(|V| V.split(',').map(|X| &*Box::leak(X.to_string().into_boxed_str())).collect()).unwrap_or_else(|| vec!["listing", "bare", "+hold", "+callback", "+both", "copyfileex", "own", "transfer", "robocopy-mt16"]);
	let mut Times: Vec<Vec<f64>> = vec![Vec::new(); Variants.len()];
	for R in 0..Runs {
		for K in 0..Variants.len() {
			let K = (K + R) % Variants.len();
			let _ = std::fs::remove_dir_all(&Root);
			std::fs::create_dir_all(&Root).unwrap();
			std::thread::sleep(Duration::from_secs(2));
			let Dst = Root.join("small");
			let T = Instant::now();
			match Variants[K] {
				"listing" => {
					let (mut F, mut D) = (Vec::new(), Vec::new());
					list(&Src, &Src, &mut F, &mut D);
				}
				"bare" => bare(&Src, &Dst, &Files, &Dirs, false, false, false),
				"+hold" => bare(&Src, &Dst, &Files, &Dirs, true, false, false),
				"+callback" => bare(&Src, &Dst, &Files, &Dirs, false, true, false),
				"+both" => bare(&Src, &Dst, &Files, &Dirs, true, true, false),
				"copyfileex" => bare(&Src, &Dst, &Files, &Dirs, false, false, true),
				"own" => bare_with(&Src, &Dst, &Files, &Dirs, false, false, false, true),
				"spread" => {
					let mut ByDir: std::collections::BTreeMap<PathBuf, Vec<PathBuf>> = Default::default();
					for F in &Files {
						ByDir.entry(F.parent().unwrap().to_path_buf()).or_default().push(F.clone());
					}
					let Lists: Vec<Vec<PathBuf>> = ByDir.into_values().collect();
					let mut Spread = Vec::with_capacity(Files.len());
					for I in 0..Lists.iter().map(Vec::len).max().unwrap_or(0) {
						for L in &Lists {
							if let Some(F) = L.get(I) {
								Spread.push(F.clone());
							}
						}
					}
					bare(&Src, &Dst, &Spread, &Dirs, false, false, false)
				}
				"transfer" => {
					let Tracker = Arc::new(fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
					let _ = fw_win::fastcopy::transfer(fw_win::fileops::Transfer::Copy, std::slice::from_ref(&Src), &Root, Tracker);
				}
				"robocopy1" | "robocopyJ" => {
					let mut c = std::process::Command::new("robocopy");
					c.arg(&Src).arg(&Dst).args(["/E", "/NFL", "/NDL", "/NJH", "/NJS", "/NP", "/R:0", "/W:0"]);
					if Variants[K] == "robocopyJ" {
						c.arg("/J");
					}
					let _ = c.stdout(std::process::Stdio::null()).status();
				}
				"pscopy" => {
					let _ = std::process::Command::new("powershell")
						.args(["-NoProfile", "-Command", &format!("Copy-Item -LiteralPath '{}' -Destination '{}' -Recurse", Src.display(), Dst.display())])
						.stdout(std::process::Stdio::null())
						.status();
				}
				"cmdcopy" => {
					std::fs::create_dir_all(&Dst).unwrap();
					let Script = format!(r#"for /d %d in ("{}\*") do @(mkdir "{}\%~nxd" & copy /y "%d\*.*" "{}\%~nxd" >nul)"#, Src.display(), Dst.display(), Dst.display());
					use std::os::windows::process::CommandExt;
					let _ = std::process::Command::new("cmd").raw_arg(format!("/c {Script}")).stdout(std::process::Stdio::null()).status();
				}
				"xcopy" => {
					let _ = std::process::Command::new("xcopy").arg(&Src).arg(format!("{}\\", Dst.display())).args(["/E", "/I", "/Q", "/Y"]).stdout(std::process::Stdio::null()).status();
				}
				_ => {
					let _ = std::process::Command::new("robocopy")
						.arg(&Src)
						.arg(&Dst)
						.args(["/E", "/NFL", "/NDL", "/NJH", "/NJS", "/NP", "/R:0", "/W:0", "/MT:16"])
						.stdout(std::process::Stdio::null())
						.status();
				}
			}
			Times[K].push(T.elapsed().as_secs_f64() * 1000.0);
		}
	}
	let _ = std::fs::remove_dir_all(&Root);
	for (K, V) in Variants.iter().enumerate() {
		let mut T = Times[K].clone();
		T.sort_by(f64::total_cmp);
		println!("  {V:14} {:>7.0} ms   runs {:?}", T[T.len() / 2], T.iter().map(|X| X.round()).collect::<Vec<_>>());
	}

}
