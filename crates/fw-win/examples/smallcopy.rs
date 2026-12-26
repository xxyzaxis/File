use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use windows::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, COPYFILE2_EXTENDED_PARAMETERS, CopyFile2};
use windows::core::PCWSTR;

fn files(Src: &Path) -> Vec<PathBuf> {

	let mut V = Vec::new();
	for D in std::fs::read_dir(Src).unwrap().flatten() {
		if D.path().is_dir() && !D.path().ends_with("büyük") {
			for F in std::fs::read_dir(D.path()).unwrap().flatten() {
				V.push(F.path());
			}
		}
	}
	V

}

fn run(Name: &str, List: &[PathBuf], Src: &Path, Dst: &Path, Threads: usize, F: impl Fn(&Path, &Path) + Sync) {

	let _ = std::fs::remove_dir_all(Dst);
	for D in std::fs::read_dir(Src).unwrap().flatten() {
		if D.path().is_dir() {
			std::fs::create_dir_all(Dst.join(D.file_name())).unwrap();
		}
	}
	let Next = AtomicUsize::new(0);
	let T = Instant::now();
	std::thread::scope(|S| {
		for _ in 0..Threads {
			S.spawn(|| {
				loop {
					let I = Next.fetch_add(1, Ordering::Relaxed);
					let Some(P) = List.get(I) else { return };
					let Rel = P.strip_prefix(Src).unwrap();
					F(P, &Dst.join(Rel));
				}
			});
		}
	});
	println!("{Name:12} {Threads:2} threads: {:.2} s ({:.0} files/s)", T.elapsed().as_secs_f32(), List.len() as f32 / T.elapsed().as_secs_f32());
	let _ = std::fs::remove_dir_all(Dst);

}

fn copyfile2(A: &Path, B: &Path) {

	let (Wa, Wb) = (fw_win::wide::long_path(A), fw_win::wide::long_path(B));
	let Params = COPYFILE2_EXTENDED_PARAMETERS {
		dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
		dwCopyFlags: windows::Win32::Storage::FileSystem::COPYFILE_FLAGS(COPY_FILE_FAIL_IF_EXISTS.0),
		..Default::default()
	};
	unsafe { CopyFile2(PCWSTR(Wa.as_ptr()), PCWSTR(Wb.as_ptr()), Some(&Params)).unwrap() }

}

fn manual(A: &Path, B: &Path) {

	use std::io::{Read, Write};

	let mut Src = std::fs::OpenOptions::new().read(true).custom_flags(0x0800_0000u32).open(A).unwrap();
	let Meta = Src.metadata().unwrap();
	let mut Buf = Vec::with_capacity(Meta.len() as usize);
	Src.read_to_end(&mut Buf).unwrap();
	let mut Dst = std::fs::OpenOptions::new().write(true).create_new(true).open(B).unwrap();
	Dst.write_all(&Buf).unwrap();
	let Times = std::fs::FileTimes::new().set_modified(Meta.modified().unwrap()).set_accessed(Meta.accessed().unwrap());
	Dst.set_times(Times).unwrap();

}

fn main() {

	let mut Args = std::env::args().skip(1);
	let Work = PathBuf::from(Args.next().expect("work dir"));
	let Threads: usize = Args.next().and_then(|S| S.parse().ok()).unwrap_or(16);
	let Src = Work.join("kaynak");
	let List = files(&Src);
	println!("{} files", List.len());
	let mut ByDir: Vec<Vec<PathBuf>> = Vec::new();
	for F in &List {
		match ByDir.iter_mut().find(|V| V[0].parent() == F.parent()) {
			Some(V) => V.push(F.clone()),
			None => ByDir.push(vec![F.clone()]),
		}
	}
	let mut Spread = Vec::new();
	for I in 0.. {
		let Before = Spread.len();
		for V in &ByDir {
			if let Some(F) = V.get(I) {
				Spread.push(F.clone());
			}
		}
		if Spread.len() == Before {
			break;
		}
	}
	for Th in [Threads, Threads * 2] {
		run("CopyFile2", &List, &Src, &Work.join("m-a"), Th, copyfile2);
		run("CF2 spread", &Spread, &Src, &Work.join("m-s"), Th, copyfile2);
		run("read/write", &List, &Src, &Work.join("m-b"), Th, manual);
		run("std::fs::copy", &List, &Src, &Work.join("m-c"), Th, |A, B| {
			std::fs::copy(A, B).unwrap();
		});
		let Body = vec![7u8; 4096];
		run("write only", &List, &Src, &Work.join("m-d"), Th, |_, B| std::fs::write(B, &Body).unwrap());
		run("empty create", &List, &Src, &Work.join("m-e"), Th, |_, B| {
			std::fs::File::create(B).unwrap();
		});
	}

}
