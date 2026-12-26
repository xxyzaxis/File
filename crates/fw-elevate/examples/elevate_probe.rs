fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	if let Some(I) = Args.iter().position(|A| A == "mft") {
		return probe_mft(Args.get(I + 1).map(|S| S.as_str()));
	}
	let Sid = fw_elevate::win::user_sid();
	println!("user: {Sid:?}");
	println!("this process elevated: {}", fw_elevate::win::is_elevated());
	println!("installed copy would be: {}", fw_elevate::win::installed_exe().display());
	let Some(Sid) = Sid else { return };
	println!("task there: {}", fw_elevate::win::task_exists(&Sid));
	println!("call without a helper: {:?}", fw_elevate::win::call(&fw_elevate::Request::Version));

	let Exe = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join(fw_elevate::EXE_NAME);
	let mut Child = std::process::Command::new(&Exe).arg("serve").spawn().expect("the helper beside (cargo build -p fw-elevate)");
	std::thread::sleep(std::time::Duration::from_millis(500));
	println!("call to a helper outside Program Files: {:?}", fw_elevate::win::call(&fw_elevate::Request::Version));
	let _ = Child.kill();

}

fn probe_mft(Letter: Option<&str>) {

	let Some(fw_elevate::Request::Mft(Letter)) = Letter.and_then(|L| fw_elevate::Request::parse(&format!("mft {L}"))) else {
		println!("usage: elevate_probe mft <one capital drive letter>, for example: mft D");
		return;
	};
	println!("helper version in this build: {}, asking for the file table of {Letter}: ...", fw_elevate::HELPER_VERSION);
	println!("version question first: {:?}", fw_elevate::win::call(&fw_elevate::Request::Version));
	let (mut Links, mut Dirs, mut Bytes, mut Top) = (0u64, 0u64, 0u64, Vec::new());
	let mut TopDirs: Vec<(u32, String)> = Vec::new();
	let mut Inside: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
	let Started = std::time::Instant::now();
	let mut LastReport = Started;
	let Cancel = std::sync::atomic::AtomicBool::new(false);
	let R = fw_elevate::win::call_mft(
		Letter,
		&Cancel,
		|L| {
			Links += 1;
			Dirs += L.dir as u64;
			Bytes += L.size;
			if L.parent == 5 && Top.len() < 15 {
				Top.push(format!("{}{}", L.name, if L.dir { "\\" } else { "" }));
			}
			if L.parent == 5 && L.dir {
				TopDirs.push((L.record, L.name.to_string()));
			}
			*Inside.entry(L.parent).or_default() += 1;
		},
		|N| {
			if LastReport.elapsed().as_secs() >= 2 {
				println!("  {N} names so far ({:.1} s)", Started.elapsed().as_secs_f32());
				LastReport = std::time::Instant::now();
			}
		},
	);
	match R {
		Ok(N) => {
			println!("done in {:.2} s: {N} names, {Dirs} of them folders, {:.2} GB in files (a hard-linked file once per name)", Started.elapsed().as_secs_f32(), Bytes as f64 / 1e9);
			println!("top folder: {}", Top.join("  "));
			for (Record, Name) in &TopDirs {
				println!("  {Name}\\: {} names directly inside", Inside.get(Record).copied().unwrap_or(0));
			}
		}
		Err(E) => println!("no table after {:.2} s: {E:?}  (BadMagic = an old helper: turn the switch off and on to replace it; Helper(1) = not a fixed NTFS drive, Helper(2) = could not read it)", Started.elapsed().as_secs_f32()),
	}

}
