use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::thumbs::Bgra;

pub const DECODABLE: &[&str] = &["png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "ico", "tif", "tiff", "qoi"];

pub fn decodable(path: &Path) -> bool {
	ext_of(path).is_some_and(|E| DECODABLE.contains(&E.as_str()))
}

fn ext_of(path: &Path) -> Option<String> {
	path.extension().and_then(|E| E.to_str()).map(|E| E.to_ascii_lowercase())
}

pub fn open_oriented(path: &Path) -> anyhow::Result<image::RgbaImage> {

	use image::ImageDecoder;
	let mut Decoder = image::ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
	let Orientation = Decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
	image::Limits::default().reserve(Decoder.total_bytes())?;
	let mut Img = image::DynamicImage::from_decoder(Decoder)?;
	Img.apply_orientation(Orientation);
	Ok(Img.into_rgba8())

}

pub fn fit(Img: image::RgbaImage, MaxSide: u32) -> image::RgbaImage {

	let (W, H) = Img.dimensions();
	let Longest = W.max(H);
	if MaxSide == 0 || Longest <= MaxSide {
		return Img;
	}
	let Scale = MaxSide as f64 / Longest as f64;
	let (Nw, Nh) = (((W as f64 * Scale).round() as u32).max(1), ((H as f64 * Scale).round() as u32).max(1));
	image::imageops::thumbnail(&Img, Nw, Nh)

}

pub fn to_bgra(Img: &image::RgbaImage) -> Bgra {

	let mut Data = Img.as_raw().clone();
	for Px in Data.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Bgra { width: Img.width(), height: Img.height(), data: Data }

}

fn cache_root() -> Option<PathBuf> {
	std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|H| PathBuf::from(H).join(".cache"))).map(|C| C.join("thumbnails"))
}

fn bucket(Size: u32) -> (&'static str, u32) {
	match Size {
		0..=128 => ("normal", 128),
		129..=256 => ("large", 256),
		257..=512 => ("x-large", 512),
		_ => ("xx-large", 1024),
	}
}

fn md5_hex(S: &str) -> String {

	use md5::Digest;
	let D = md5::Md5::digest(S.as_bytes());
	D.iter().map(|B| format!("{B:02x}")).collect()

}

fn mtime_secs(path: &Path) -> Option<u64> {
	std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|D| D.as_secs())
}

fn cache_file(Root: &Path, path: &Path, Size: u32) -> Option<(PathBuf, String)> {

	let Abs = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().ok()?.join(path) };
	let Uri = uri_of(&Abs);
	let (Dir, _) = bucket(Size);
	Some((Root.join(Dir).join(format!("{}.png", md5_hex(&Uri))), Uri))

}

fn read_cached(Root: &Path, path: &Path, Size: u32) -> Option<image::RgbaImage> {

	let Want = mtime_secs(path)?;
	let (_, Px) = bucket(Size);
	for S in [Px, 256, 512, 1024].into_iter().filter(|S| *S >= Px) {
		let (File, _) = cache_file(Root, path, S)?;
		let Ok(F) = std::fs::File::open(&File) else { continue };
		let Decoder = png::Decoder::new(std::io::BufReader::new(F));
		let Ok(mut Reader) = Decoder.read_info() else { continue };
		let Mtime = Reader.info().uncompressed_latin1_text.iter().find(|t| t.keyword == "Thumb::MTime").and_then(|t| t.text.parse::<u64>().ok());
		if Mtime != Some(Want) {
			continue;
		}
		let Some(BufSize) = Reader.output_buffer_size() else { continue };
		let mut Buf = vec![0; BufSize];
		let Ok(Info) = Reader.next_frame(&mut Buf) else { continue };
		Buf.truncate(Info.buffer_size());
		let Rgba: Vec<u8> = match Info.color_type {
			png::ColorType::Rgba => Buf,
			png::ColorType::Rgb => Buf.chunks_exact(3).flat_map(|P| [P[0], P[1], P[2], 255]).collect(),
			png::ColorType::GrayscaleAlpha => Buf.chunks_exact(2).flat_map(|P| [P[0], P[0], P[0], P[1]]).collect(),
			png::ColorType::Grayscale => Buf.iter().flat_map(|&G| [G, G, G, 255]).collect(),
			_ => continue,
		};
		if Info.bit_depth != png::BitDepth::Eight {
			continue;
		}
		return image::RgbaImage::from_raw(Info.width, Info.height, Rgba);
	}
	None

}

fn write_cached(Root: &Path, path: &Path, Size: u32, Img: &image::RgbaImage) {

	let (Some((File, Uri)), Some(Mtime)) = (cache_file(Root, path, Size), mtime_secs(path)) else { return };
	if path.starts_with(Root) {
		return;
	}
	let Some(Dir) = File.parent() else { return };
	if std::fs::create_dir_all(Dir).is_err() {
		return;
	}
	let Tmp = Dir.join(format!(".{}.{}.tmp", File.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
	let IsOk = (|| -> anyhow::Result<()> {
		use std::os::unix::fs::OpenOptionsExt;
		let F = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&Tmp)?;
		let mut Enc = png::Encoder::new(std::io::BufWriter::new(F), Img.width(), Img.height());
		Enc.set_color(png::ColorType::Rgba);
		Enc.set_depth(png::BitDepth::Eight);
		Enc.set_compression(png::Compression::Fast);
		Enc.add_text_chunk("Thumb::URI".into(), Uri.clone())?;
		Enc.add_text_chunk("Thumb::MTime".into(), Mtime.to_string())?;
		Enc.add_text_chunk("Software".into(), "foldwick".into())?;
		let mut W = Enc.write_header()?;
		W.write_image_data(Img.as_raw())?;
		W.finish()?;
		Ok(())
	})()
	.is_ok();
	if IsOk {
		let _ = std::fs::rename(&Tmp, &File);
	} else {
		let _ = std::fs::remove_file(&Tmp);
	}

}

fn private_dir() -> Option<PathBuf> {

	use std::os::unix::fs::{DirBuilderExt, MetadataExt};
	let Base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
	let Dir = Base.join(format!("fw-thumbs-{}", unsafe { libc::getuid() }));
	let _ = std::fs::DirBuilder::new().mode(0o700).create(&Dir);
	let M = std::fs::symlink_metadata(&Dir).ok()?;
	(M.is_dir() && M.uid() == unsafe { libc::getuid() } && M.mode() & 0o077 == 0).then_some(Dir)

}

struct Thumbnailer {
	exec: String,
	mimes: Vec<String>,
}

fn data_dirs() -> Vec<PathBuf> {

	let mut V = Vec::new();
	if let Some(D) = dirs::data_dir() {
		V.push(D);
	}
	let Sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
	V.extend(Sys.split(':').filter(|S| !S.is_empty()).map(PathBuf::from));
	V

}

fn thumbnailers() -> &'static [Thumbnailer] {

	static T: std::sync::OnceLock<Vec<Thumbnailer>> = std::sync::OnceLock::new();
	T.get_or_init(|| {
		let mut Out = Vec::new();
		for D in data_dirs() {
			let Ok(Rd) = std::fs::read_dir(D.join("thumbnailers")) else { continue };
			for E in Rd.flatten() {
				let Ok(Text) = std::fs::read_to_string(E.path()) else { continue };
				let (mut Exec, mut Mimes) = (String::new(), Vec::new());
				for Line in Text.lines() {
					if let Some(V) = Line.strip_prefix("Exec=") {
						Exec = V.trim().to_string();
					} else if let Some(V) = Line.strip_prefix("MimeType=") {
						Mimes = V.split(';').filter(|M| !M.is_empty()).map(str::to_string).collect();
					}
				}
				if !Exec.is_empty() && !Mimes.is_empty() {
					Out.push(Thumbnailer { exec: Exec, mimes: Mimes });
				}
			}
		}
		Out
	})

}

pub fn mime_of(path: &Path) -> Option<&'static str> {

	static GLOBS: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
	let Map = GLOBS.get_or_init(|| {
		let mut M = std::collections::HashMap::new();
		for D in data_dirs().into_iter().rev() {
			let Ok(Text) = std::fs::read_to_string(D.join("mime/globs2")) else { continue };
			for Line in Text.lines().filter(|L| !L.starts_with('#')) {
				let mut Parts = Line.splitn(3, ':');
				let (_, Mime, Glob) = (Parts.next(), Parts.next(), Parts.next());
				if let (Some(Mime), Some(Glob)) = (Mime, Glob) {
					if let Some(Ext) = Glob.split(':').next().and_then(|G| G.strip_prefix("*.")) {
						if !Ext.contains(['*', '[', '?']) {
							M.entry(Ext.to_ascii_lowercase()).or_insert_with(|| Mime.to_string());
						}
					}
				}
			}
		}
		M
	});
	Map.get(&ext_of(path)?).map(String::as_str)

}

fn thumbnail_mime(path: &Path) -> Option<&'static str> {

	if crate::mpegts::has_shared_extension(path) {
		return crate::mpegts::is_transport_stream_file(path).then_some("video/mp2t");
	}
	mime_of(path)

}

fn thumbnailer_for(Mime: &str) -> Option<&'static Thumbnailer> {
	thumbnailers().iter().find(|t| t.mimes.iter().any(|X| X == Mime))
}

pub fn has_system_thumbnailer(path: &Path) -> bool {
	thumbnail_mime(path).is_some_and(|M| thumbnailer_for(M).is_some())
}

fn run_thumbnailer(path: &Path, Px: u32) -> Option<image::RgbaImage> {

	let t = thumbnailer_for(thumbnail_mime(path)?)?;
	let Out = private_dir()?.join(format!("{}-{:x}.png", std::process::id(), {
		use std::hash::{Hash, Hasher};
		let mut h = std::collections::hash_map::DefaultHasher::new();
		path.hash(&mut h);
		h.finish()
	}));
	let Uri = uri_of(path);
	let Args: Vec<String> = split_args(&t.exec)
		.into_iter()
		.map(|A| {
			A.replace("%i", &path.to_string_lossy()).replace("%u", &Uri).replace("%o", &Out.to_string_lossy()).replace("%s", &Px.to_string()).replace("%%", "%")
		})
		.collect();
	let (Prog, Rest) = Args.split_first()?;
	let mut Child = Command::new(Prog).args(Rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
	let Start = std::time::Instant::now();
	loop {
		match Child.try_wait() {
			Ok(Some(_)) => break,
			Ok(None) if Start.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(15)),
			_ => {
				let _ = Child.kill();
				let _ = Child.wait();
				let _ = std::fs::remove_file(&Out);
				return None;
			}
		}
	}
	let Img = image::open(&Out).ok().map(|I| I.into_rgba8());
	let _ = std::fs::remove_file(&Out);
	Img

}

fn uri_of(P: &Path) -> String {

	use std::os::unix::ffi::OsStrExt;
	let mut S = String::from("file://");
	for &B in P.as_os_str().as_bytes() {
		if B.is_ascii_alphanumeric() || b"/-_.~!$&'()*+,;=:@".contains(&B) {
			S.push(B as char);
		} else {
			S.push_str(&format!("%{B:02X}"));
		}
	}
	S

}

pub(crate) fn split_args(S: &str) -> Vec<String> {

	let mut Out = Vec::new();
	let mut Cur = String::new();
	let mut Quote: Option<char> = None;
	let mut Any = false;
	for Ch in S.chars() {
		match (Quote, Ch) {
			(Some(Q), C) if C == Q => Quote = None,
			(Some(_), C) => Cur.push(C),
			(None, '"' | '\'') => {
				Quote = Some(Ch);
				Any = true;
			}
			(None, C) if C.is_whitespace() => {
				if Any || !Cur.is_empty() {
					Out.push(std::mem::take(&mut Cur));
					Any = false;
				}
			}
			(None, C) => Cur.push(C),
		}
	}
	if Any || !Cur.is_empty() {
		Out.push(Cur);
	}
	Out

}

pub fn thumbnail(path: &Path, Size: u32) -> Option<Bgra> {
	thumbnail_in(&cache_root()?, path, Size)
}

fn thumbnail_in(Root: &Path, path: &Path, Size: u32) -> Option<Bgra> {

	let Size = Size.max(16);
	if let Some(Img) = read_cached(Root, path, Size) {
		return Some(to_bgra(&fit(Img, Size)));
	}
	let (_, Px) = bucket(Size);
	let Made = if crate::embedded_thumb::handles(path)
		&& let Some(Img) = crate::embedded_thumb::preview_rgba(path, Px)
	{
		Some(Img)
	} else if decodable(path) {
		open_oriented(path).ok().map(|I| fit(I, Px))
	} else if has_system_thumbnailer(path) {
		run_thumbnailer(path, Px).map(|I| fit(I, Px)).filter(|I| I.width() > 0)
	} else {
		None
	}?;
	write_cached(Root, path, Size, &Made);
	Some(to_bgra(&fit(Made, Size)))

}

pub fn has_provider(Ext: &str) -> bool {

	let P = Path::new("x").with_extension(Ext);
	if crate::mpegts::has_shared_extension(&P) {
		return thumbnailer_for("video/mp2t").is_some();
	}
	decodable(&P) || has_system_thumbnailer(&P)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-thumbnails-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn a_thumbnail_is_made_then_read_back_from_the_cache() {

		let D = scratch("cache");
		let Cache = D.join("cache");
		let P = D.join("pic.png");
		image::RgbaImage::from_fn(400, 200, |X, _| image::Rgba([(X % 256) as u8, 0, 0, 255])).save(&P).unwrap();
		let t = thumbnail_in(&Cache, &P, 96).unwrap();
		assert_eq!((t.width, t.height, t.data.len()), (96, 48, 96 * 48 * 4));
		let (File, Uri) = cache_file(&Cache, &P, 96).unwrap();
		assert!(File.starts_with(Cache.join("normal")));
		let Cached = read_cached(&Cache, &P, 96).unwrap();
		assert_eq!(Cached.dimensions(), (128, 64));
		assert!(Uri.starts_with("file:///"));
		let Later = std::time::SystemTime::now() + Duration::from_secs(5);
		std::fs::File::options().write(true).open(&P).unwrap().set_modified(Later).unwrap();
		assert!(read_cached(&Cache, &P, 96).is_none());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn cache_names_follow_the_spec() {

		assert_eq!(bucket(96), ("normal", 128));
		assert_eq!(bucket(200), ("large", 256));
		assert_eq!(bucket(1000), ("xx-large", 1024));
		assert_eq!(md5_hex("file:///home/jens/photos/me.png"), "c6ee772d9e49320e97ec29a7eb5b1697");
		assert_eq!(uri_of(Path::new("/tmp/a b/ç (1).txt")), "file:///tmp/a%20b/%C3%A7%20(1).txt");

	}

	#[test]
	fn exec_lines_split_like_a_shell() {
		assert_eq!(split_args(r#"thumb -s %s "%i" '%o'"#), vec!["thumb", "-s", "%s", "%i", "%o"]);
	}
}
