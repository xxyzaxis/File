use std::path::{Path, PathBuf};
use std::time::Instant;

use fw_win::thumbs::{Bgra, Kind, get_image};

fn rgba(B: &Bgra) -> image::RgbaImage {

	let mut Px = B.data.clone();
	for P in Px.chunks_exact_mut(4) {
		P.swap(0, 2);
	}
	image::RgbaImage::from_raw(B.width, B.height, Px).unwrap()

}

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	if Args.len() < 3 {
		eprintln!("usage: embedded_probe <size px> <files> <folder> [save folder]");
		std::process::exit(2);
	}
	let Size: u32 = Args[0].parse().expect("size");
	let Count: usize = Args[1].parse().expect("files");
	let Save: Option<PathBuf> = Args.get(3).map(PathBuf::from);
	fw_win::shell::ensure_com();
	let Folder = Args[2].replace('/', "\\");
	let mut Files: Vec<PathBuf> = std::fs::read_dir(&Folder).expect("folder").flatten().map(|E| E.path()).filter(|P| fw_win::embedded_thumb::handles(P)).collect();
	Files.sort();
	Files.truncate(Count);
	let (mut OursMs, mut ShellMs, mut Made, mut none, mut Turned) = (0.0f64, 0.0f64, 0usize, 0usize, 0usize);
	for (I, P) in Files.iter().enumerate() {
		let Name = P.file_name().unwrap().to_string_lossy().into_owned();
		let T = Instant::now();
		let Ours = fw_win::embedded_thumb::thumbnail(P, Size);
		let OMs = T.elapsed().as_secs_f64() * 1000.0;
		fw_win::embedded_thumb::set_enabled(false);
		let T = Instant::now();
		let Shell = get_image(Path::new(P), Size, Kind::ThumbnailOnly).ok();
		let SMs = T.elapsed().as_secs_f64() * 1000.0;
		fw_win::embedded_thumb::set_enabled(true);
		let Dims = |B: &Option<Bgra>| B.as_ref().map_or("none".to_string(), |B| format!("{}x{}", B.width, B.height));
		let SameWay = match (&Ours, &Shell) {
			(Some(A), Some(B)) => (A.width >= A.height) == (B.width >= B.height),
			_ => true,
		};
		println!("{Name:<28} ours {OMs:6.1} ms {:<9} shell {SMs:7.1} ms {:<9}{}", Dims(&Ours), Dims(&Shell), if SameWay { "" } else { "  TURNED DIFFERENTLY" });
		match &Ours {
			Some(_) => {
				Made += 1;
				OursMs += OMs;
				ShellMs += SMs;
			}
			None => none += 1,
		}
		if !SameWay {
			Turned += 1;
		}
		if let (Some(Dir), Some(A), Some(B), true) = (&Save, &Ours, &Shell, I < 6) {
			let (A, B) = (rgba(A), rgba(B));
			let mut Both = image::RgbaImage::from_pixel(A.width() + B.width() + 8, A.height().max(B.height()), image::Rgba([40, 40, 40, 255]));
			image::imageops::overlay(&mut Both, &A, 0, 0);
			image::imageops::overlay(&mut Both, &B, A.width() as i64 + 8, 0);
			let _ = std::fs::create_dir_all(Dir);
			let _ = Both.save(Dir.join(format!("pair-{I}.png")));
		}
	}
	println!("\n{} files: {Made} from their own preview, {none} left to the shell, {Turned} turned differently", Files.len());
	if Made > 0 {
		println!("where ours was used: ours {:.1} ms a file, the shell {:.1} ms a file ({:.0} times)", OursMs / Made as f64, ShellMs / Made as f64, ShellMs / OursMs.max(0.001));
	}

}
