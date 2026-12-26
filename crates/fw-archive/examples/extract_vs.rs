use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

fn timed(F: impl FnOnce() -> bool) -> Option<f64> {

	let T = Instant::now();
	F().then(|| T.elapsed().as_secs_f64())

}

fn files_in(D: &Path) -> usize {
	std::fs::read_dir(D).map_or(0, |Rd| {
		Rd.flatten().map(|E| if E.file_type().is_ok_and(|T| T.is_dir()) { files_in(&E.path()) } else { 1 }).sum()
	})
}

fn main() {

	let mut A = std::env::args().skip(1);
	let Dest = PathBuf::from(A.next().expect("dest dir"));
	let Rounds: usize = A.next().expect("rounds").parse().unwrap();
	let Archives: Vec<PathBuf> = A.map(PathBuf::from).collect();
	let Seven = std::env::var("SEVENZIP").unwrap_or_else(|_| "7z".into());
	for Arc in &Archives {
		let Name = Arc.file_name().unwrap().to_string_lossy().into_owned();
		let mut Best: [Option<f64>; 3] = [None; 3];
		let mut Counts = [0usize; 3];
		for R in 0..Rounds {
			for K in 0..3 {
				let Which = (K + R) % 3;
				let D = Dest.join(format!("{Which}"));
				let _ = std::fs::remove_dir_all(&D);
				std::fs::create_dir_all(&D).unwrap();
				let T = match Which {
					0 => timed(|| fw_archive::extract(Arc, &D, &mut |_| {}, &|| false).is_ok()),
					1 => timed(|| Command::new(&Seven).args(["x", "-y", "-bso0", "-bsp0"]).arg(Arc).arg(format!("-o{}", D.display())).status().is_ok_and(|S| S.success())),
					_ => timed(|| Command::new(r"C:\Windows\System32\tar.exe").arg("-xf").arg(Arc).arg("-C").arg(&D).status().is_ok_and(|S| S.success())),
				};
				Counts[Which] = files_in(&D);
				if let Some(T) = T {
					Best[Which] = Some(Best[Which].map_or(T, |B: f64| B.min(T)));
				}
				let _ = std::fs::remove_dir_all(&D);
			}
		}
		let S = |V: Option<f64>| V.map_or("failed".to_string(), |V| format!("{V:.2} s"));
		println!("{Name}: foldwick {} ({} files) | 7z {} ({}) | Windows tar {} ({})", S(Best[0]), Counts[0], S(Best[1]), Counts[1], S(Best[2]), Counts[2]);
	}

}
