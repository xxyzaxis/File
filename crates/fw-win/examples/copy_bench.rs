use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn arg(Name: &str) -> Option<String> {

	let Args: Vec<String> = std::env::args().collect();
	Args.iter().position(|a| a == Name).and_then(|I| Args.get(I + 1).cloned())

}

fn fill(Buf: &mut [u8], Seed: u64) {

	let mut X = Seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
	for Chunk in Buf.chunks_mut(8) {
		X ^= X << 13;
		X ^= X >> 7;
		X ^= X << 17;
		let B = X.to_le_bytes();
		Chunk.copy_from_slice(&B[..Chunk.len()]);
	}

}

fn make_set(Root: &Path, Name: &str) -> PathBuf {

	let Dir = Root.join(Name);
	let Done = Root.join(format!(".{Name}-done"));
	if Done.exists() {
		return Dir;
	}
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	match Name {
		"small" => {
			let mut Buf = vec![0u8; 4096];
			for I in 0..10_000u64 {
				let Sub = Dir.join(format!("d{:03}", I % 100));
				if I < 100 {
					std::fs::create_dir_all(&Sub).unwrap();
				}
				fill(&mut Buf, I);
				std::fs::write(Sub.join(format!("file{I:05}.bin")), &Buf).unwrap();
			}
		}
		"mixed" => {
			for I in 0..150u64 {
				let Mb = 1 + (I * 37 % 40);
				let mut Buf = vec![0u8; (Mb * 1024 * 1024) as usize];
				fill(&mut Buf, 1000 + I);
				std::fs::write(Dir.join(format!("clip{I:03}.bin")), &Buf).unwrap();
			}
		}
		"big" => {
			use std::io::Write;
			let mut f = std::io::BufWriter::with_capacity(8 << 20, std::fs::File::create(Dir.join("big.bin")).unwrap());
			let mut Buf = vec![0u8; 8 << 20];
			for I in 0..512u64 {
				fill(&mut Buf, 5000 + I);
				f.write_all(&Buf).unwrap();
			}
		}
		_ => panic!("unknown set {Name}"),
	}
	std::fs::write(Done, "").unwrap();
	Dir

}

fn tally(Dir: &Path) -> (u64, u64) {

	let (mut Files, mut Bytes) = (0, 0);
	let mut Stack = vec![Dir.to_path_buf()];
	while let Some(D) = Stack.pop() {
		for e in std::fs::read_dir(&D).into_iter().flatten().flatten() {
			let Ok(M) = e.metadata() else { continue };
			if M.is_dir() {
				Stack.push(e.path());
			} else {
				Files += 1;
				Bytes += M.len();
			}
		}
	}
	(Files, Bytes)

}

fn warm(Dir: &Path) {

	let mut Stack = vec![Dir.to_path_buf()];
	let mut Buf = vec![0u8; 8 << 20];
	while let Some(D) = Stack.pop() {
		for e in std::fs::read_dir(&D).into_iter().flatten().flatten() {
			if e.path().is_dir() {
				Stack.push(e.path());
			} else if let Ok(mut f) = std::fs::File::open(e.path()) {
				use std::io::Read;
				while f.read(&mut Buf).is_ok_and(|N| N > 0) {}
			}
		}
	}

}

fn run(Cmd: &mut Command) -> anyhow::Result<std::process::ExitStatus> {

	use std::os::windows::process::CommandExt;
	Ok(Cmd.creation_flags(0x0800_0000u32).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status()?)

}

fn copy(Tool: &str, Src: &Path, Dst: &Path) -> anyhow::Result<()> {

	let Name = Src.file_name().unwrap();
	match Tool {
		"foldwick" => {
			let Tracker = Arc::new(fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
			anyhow::ensure!(fw_win::fastcopy::transfer(fw_win::fileops::Transfer::Copy, &[Src.to_path_buf()], Dst, Tracker)?, "stopped");
		}
		"windows" => fw_win::bench::shell_copy_quiet(&[Src.to_path_buf()], Dst)?,
		"robocopy" | "robocopy-mt16" => {
			let mut c = Command::new("robocopy");
			c.arg(Src).arg(Dst.join(Name)).args(["/E", "/NFL", "/NDL", "/NJH", "/NJS", "/NP", "/R:0", "/W:0"]);
			if Tool == "robocopy-mt16" {
				c.arg("/MT:16");
			}
			let St = run(&mut c)?;
			anyhow::ensure!(St.code().is_some_and(|c| c < 8), "robocopy exit {St}");
		}
		"fastcopy" => {
			let Exe = std::env::var("FW_BENCH_FASTCOPY")?;
			let Console = Path::new(&Exe).file_name().is_some_and(|N| N.eq_ignore_ascii_case("fcp.exe"));
			let mut c = Command::new(&Exe);
			c.arg("/cmd=force_copy");
			if !Console {
				c.args(["/no_ui", "/auto_close"]);
			}
			let St = run(c.arg(Src).arg(format!("/to={}\\", Dst.display())))?;
			anyhow::ensure!(St.success(), "fastcopy exit {St}");
		}
		"teracopy" => {
			let Exe = std::env::var("FW_BENCH_TERACOPY")?;
			let St = run(Command::new(Exe).arg("Copy").arg(Src).arg(Dst).args(["/OverwriteAll", "/Close"]))?;
			anyhow::ensure!(St.success(), "teracopy exit {St}");
		}
		T => anyhow::bail!("unknown tool {T}"),
	}
	Ok(())

}

fn median(mut V: Vec<f64>) -> Option<f64> {

	V.sort_by(f64::total_cmp);
	V.get(V.len() / 2).copied()

}

fn main() {

	fw_win::shell::ensure_com();
	let Runs: usize = arg("--runs").and_then(|S| S.parse().ok()).unwrap_or(3);
	let Sets: Vec<String> = arg("--sets").unwrap_or("small,mixed,big".into()).split(',').filter(|S| !S.is_empty()).map(String::from).collect();
	let Drives: Vec<String> = arg("--to").unwrap_or("C:,E:,F:".into()).split(',').filter(|S| !S.is_empty()).map(String::from).collect();
	let mut Tools: Vec<String> = arg("--tools").map(|S| S.split(',').map(String::from).collect()).unwrap_or_else(|| {
		vec!["foldwick".into(), "windows".into(), "robocopy".into(), "robocopy-mt16".into()]
	});
	if arg("--tools").is_none() {
		for (T, Var) in [("fastcopy", "FW_BENCH_FASTCOPY"), ("teracopy", "FW_BENCH_TERACOPY")] {
			if std::env::var_os(Var).is_some_and(|P| Path::new(&P).is_file()) {
				Tools.push(T.into());
			}
		}
	}
	let Root = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("fw-bench-copy");
	let SrcRoot = Root.join("src");
	std::fs::create_dir_all(&SrcRoot).unwrap();

	println!("drives:");
	for D in &Drives {
		let I = fw_win::drives::disk_info(Path::new(&format!("{D}\\")));
		println!(
			"  {D} {:?} {:?} seek penalty {:?} removable {} host memory buffer {:?} KiB -> DRAM-less {:?}",
			I.bus,
			I.model.clone().unwrap_or_default(),
			I.seek_penalty,
			I.removable,
			I.host_memory_buffer_kib,
			I.dramless()
		);
	}
	println!("tools: {}", Tools.join(", "));

	let mut Out = serde_json::Map::new();
	for Set in &Sets {
		let Src = make_set(&SrcRoot, Set);
		let (Files, Bytes) = tally(&Src);
		println!("\n== {Set}: {Files} files, {:.2} GB", Bytes as f64 / 1e9);
		let mut Row = serde_json::Map::new();
		for Drive in &Drives {
			let Dst = if Drive.eq_ignore_ascii_case("C:") { Root.join("dst") } else { PathBuf::from(format!("{Drive}\\fw-bench-copy-dst")) };
			let mut Times: Vec<Vec<f64>> = vec![Vec::new(); Tools.len()];
			warm(&Src);
			for R in 0..Runs {
				for K in 0..Tools.len() {
					let K = (K + R) % Tools.len();
					let _ = std::fs::remove_dir_all(&Dst);
					std::fs::create_dir_all(&Dst).unwrap();
					std::thread::sleep(Duration::from_secs(2));
					let T = Instant::now();
					let Res = copy(&Tools[K], &Src, &Dst);
					let Ms = T.elapsed().as_secs_f64() * 1000.0;
					match Res {
						Ok(()) => {
							let Got = tally(&Dst.join(Src.file_name().unwrap()));
							if Got == (Files, Bytes) {
								Times[K].push(Ms);
							} else {
								println!("  {Drive} {}: INCOMPLETE copy {Got:?} of {:?}", Tools[K], (Files, Bytes));
							}
						}
						Err(e) => println!("  {Drive} {}: {e:#}", Tools[K]),
					}
				}
			}
			let _ = std::fs::remove_dir_all(&Dst);
			let mut Cell = serde_json::Map::new();
			print!("  to {Drive}");
			for (K, T) in Tools.iter().enumerate() {
				match median(Times[K].clone()) {
					Some(Ms) => {
						print!("  {T} {:.0} ms ({:.0} MB/s)", Ms, Bytes as f64 / 1e6 / (Ms / 1000.0));
						Cell.insert(T.clone(), serde_json::json!({ "ms": Ms, "runs": Times[K] }));
					}
					None => print!("  {T} -"),
				}
			}
			println!();
			Row.insert(Drive.clone(), serde_json::Value::Object(Cell));
		}
		Out.insert(Set.clone(), serde_json::Value::Object(Row));
	}
	let path = std::env::temp_dir().join("fw-copy-bench.json");
	std::fs::write(&path, serde_json::to_vec_pretty(&serde_json::Value::Object(Out)).unwrap()).unwrap();
	println!("\nwritten: {}", path.display());

}
