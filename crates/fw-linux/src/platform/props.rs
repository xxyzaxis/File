use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use image::ImageDecoder;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editable {
	pub title: String,
	pub subject: String,
	pub tags: String,
	pub comment: String,
	pub authors: String,
}

pub fn editable(_path: &Path) -> Option<Editable> {
	None
}

pub fn set_editable(_path: &Path, _old: &Editable, _new: &Editable) -> anyhow::Result<()> {
	Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PictureInfo {
	pub width: u32,
	pub height: u32,
	pub bit_depth: u16,
	pub make: Option<String>,
	pub model: Option<String>,
	pub taken_text: Option<String>,
	pub taken_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AudioInfo {
	pub secs: Option<f64>,
	pub rate: u32,
	pub channels: u32,
}

pub(crate) fn picture_info(path: &Path) -> Option<PictureInfo> {

	let (F, _) = open_file(path)?;
	read_picture(F)

}

pub(crate) fn audio_info(path: &Path) -> Option<(AudioInfo, u64)> {

	let (mut F, Len) = open_file(path)?;
	audio(&mut F, Len, path).map(|A| (A, Len))

}

pub fn media_props(path: &Path) -> Vec<(&'static str, String)> {

	let mut Out = Vec::new();
	let Some((mut F, Len)) = open_file(path) else { return Out };
	if let Some(A) = audio(&mut F, Len, path) {
		if let Some(Secs) = A.secs {
			Out.push(("Süre", clock(Secs)));
		}
		Out.push(("Örnekleme", khz(A.rate)));
		Out.push(("Kanal", A.channels.to_string()));
	} else if let Some(Ticks) = fw_core::media_duration::duration_100ns_reader(&mut F, Len) {
		Out.push(("Süre", clock(Ticks as f64 / 10_000_000.0)));
	} else if F.seek(SeekFrom::Start(0)).is_ok()
		&& let Some(Pic) = read_picture(F)
	{
		Out.push(("Boyutlar", format!("{} × {}", Pic.width, Pic.height)));
		Out.push(("Bit derinliği", Pic.bit_depth.to_string()));
		if let Some(C) = Pic.model {
			Out.push(("Kamera", C));
		}
		if let Some(T) = Pic.taken_text {
			Out.push(("Çekim tarihi", T));
		}
	}
	Out

}

fn open_file(path: &Path) -> Option<(File, u64)> {

	let F = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
	let Md = F.metadata().ok()?;
	Md.is_file().then_some((F, Md.len()))

}

fn clock(Secs: f64) -> String {

	let S = Secs.max(0.0).round() as u64;
	format!("{:02}:{:02}:{:02}", S / 3600, S / 60 % 60, S % 60)

}

fn khz(Rate: u32) -> String {
	format!("{} kHz", Rate as f64 / 1000.0)
}

fn read_picture(F: File) -> Option<PictureInfo> {

	let Reader = image::ImageReader::new(BufReader::new(F)).with_guessed_format().ok()?;
	Reader.format()?;
	let mut Decoder = Reader.into_decoder().ok()?;
	let (Width, Height) = Decoder.dimensions();
	let BitDepth = Decoder.original_color_type().bits_per_pixel();
	let (Make, Model, TakenText, TakenMs) = Decoder
		.exif_metadata()
		.ok()
		.flatten()
		.map(|Raw| exif_all(&Raw))
		.unwrap_or((None, None, None, None));
	Some(PictureInfo { width: Width, height: Height, bit_depth: BitDepth, make: Make, model: Model, taken_text: TakenText, taken_ms: TakenMs })

}

struct Tiff<'a> {
	d: &'a [u8],
	little: bool,
}

impl Tiff<'_> {
	fn u16(&self, At: usize) -> Option<u16> {

		let B: [u8; 2] = self.d.get(At..At.checked_add(2)?)?.try_into().ok()?;
		Some(if self.little { u16::from_le_bytes(B) } else { u16::from_be_bytes(B) })

	}
	fn u32(&self, At: usize) -> Option<u32> {

		let B: [u8; 4] = self.d.get(At..At.checked_add(4)?)?.try_into().ok()?;
		Some(if self.little { u32::from_le_bytes(B) } else { u32::from_be_bytes(B) })

	}
	fn find(&self, Ifd: usize, Tag: u16) -> Option<usize> {

		let N = self.u16(Ifd)? as usize;
		(0..N).map(|I| Ifd + 2 + I * 12).find(|&E| self.u16(E) == Some(Tag))

	}
	fn text(&self, Ifd: usize, Tag: u16) -> Option<String> {

		let E = self.find(Ifd, Tag)?;
		if self.u16(E + 2)? != 2 {
			return None;
		}
		let N = self.u32(E + 4)? as usize;
		let At = if N <= 4 { E + 8 } else { self.u32(E + 8)? as usize };
		let B = self.d.get(At..At.checked_add(N)?)?;
		let S = String::from_utf8_lossy(B).trim_matches(|C: char| C == '\0' || C.is_whitespace()).to_string();
		(!S.is_empty()).then_some(S)

	}
}

fn exif_all(Raw: &[u8]) -> (Option<String>, Option<String>, Option<String>, Option<i64>) {

	let Little = match Raw.get(..4) {
		Some(b"II*\0") => true,
		Some(b"MM\0*") => false,
		_ => return (None, None, None, None),
	};
	let T = Tiff { d: Raw, little: Little };
	let Some(Ifd0) = T.u32(4).map(|V| V as usize) else { return (None, None, None, None) };
	let Make = T.text(Ifd0, 0x010f);
	let Model = T.text(Ifd0, 0x0110);
	let TakenDt = T
		.find(Ifd0, 0x8769)
		.and_then(|E| T.u32(E + 8))
		.and_then(|Exif| T.text(Exif as usize, 0x9003))
		.and_then(|S| chrono::NaiveDateTime::parse_from_str(&S, "%Y:%m:%d %H:%M:%S").ok());
	let TakenText = TakenDt.map(|D| D.format("%Y-%m-%d %H:%M").to_string());
	let TakenMs = TakenDt.map(|D| D.and_utc().timestamp_millis());
	(Make, Model, TakenText, TakenMs)

}

#[cfg(test)]
fn exif_fields(Raw: &[u8]) -> (Option<String>, Option<String>) {

	let (_, Model, Taken, _) = exif_all(Raw);
	(Model, Taken)

}

fn audio(F: &mut File, Len: u64, path: &Path) -> Option<AudioInfo> {

	F.seek(SeekFrom::Start(0)).ok()?;
	let mut Head = [0u8; 12];
	F.read_exact(&mut Head).ok()?;
	if &Head[..4] == b"RIFF" && &Head[8..12] == b"WAVE" {
		return wav(F, Len);
	}
	let Start = id3_end(&Head);
	F.seek(SeekFrom::Start(Start)).ok()?;
	let mut Magic = [0u8; 4];
	F.read_exact(&mut Magic).ok()?;
	if &Magic == b"fLaC" {
		return flac(F);
	}
	let Ext = path.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
	if matches!(Ext.as_str(), "mp3" | "mp2") {
		return mp3(F, Start, Len);
	}
	None

}

fn id3_end(Head: &[u8]) -> u64 {

	if Head.len() < 10 || &Head[..3] != b"ID3" || Head[6..10].iter().any(|B| B & 0x80 != 0) {
		return 0;
	}
	let Size = Head[6..10].iter().fold(0u64, |V, &B| (V << 7) | B as u64);
	let Footer = if Head[5] & 0x10 != 0 { 10 } else { 0 };
	10 + Size + Footer

}

fn wav(F: &mut File, Len: u64) -> Option<AudioInfo> {

	let mut At = 12u64;
	let mut Fmt: Option<(u32, u32, u32)> = None;
	let mut Data: Option<u64> = None;
	for _ in 0..64 {
		let mut H = [0u8; 8];
		F.seek(SeekFrom::Start(At)).ok()?;
		if F.read_exact(&mut H).is_err() {
			break;
		}
		let Size = u32::from_le_bytes([H[4], H[5], H[6], H[7]]) as u64;
		match &H[..4] {
			b"fmt " => {
				let mut B = [0u8; 12];
				F.read_exact(&mut B).ok()?;
				let Channels = u16::from_le_bytes([B[2], B[3]]) as u32;
				let Rate = u32::from_le_bytes([B[4], B[5], B[6], B[7]]);
				let PerSec = u32::from_le_bytes([B[8], B[9], B[10], B[11]]);
				Fmt = Some((Rate, Channels, PerSec));
			}
			b"data" => Data = Some(Size.min(Len.saturating_sub(At + 8))),
			_ => {}
		}
		if Fmt.is_some() && Data.is_some() {
			break;
		}
		At += 8 + Size + (Size & 1);
	}
	let (Rate, Channels, PerSec) = Fmt?;
	if Rate == 0 || Channels == 0 {
		return None;
	}
	let Secs = Data.filter(|_| PerSec > 0).map(|D| D as f64 / PerSec as f64);
	Some(AudioInfo { secs: Secs, rate: Rate, channels: Channels })

}

fn flac(F: &mut File) -> Option<AudioInfo> {

	let mut B = [0u8; 4 + 18];
	F.read_exact(&mut B).ok()?;
	if B[0] & 0x7f != 0 {
		return None;
	}
	let Si = &B[4..];
	let Rate = (Si[10] as u32) << 12 | (Si[11] as u32) << 4 | (Si[12] as u32) >> 4;
	let Channels = ((Si[12] >> 1) & 7) as u32 + 1;
	let Total = ((Si[13] & 0x0f) as u64) << 32 | u32::from_be_bytes([Si[14], Si[15], Si[16], Si[17]]) as u64;
	if Rate == 0 {
		return None;
	}
	let Secs = (Total > 0).then(|| Total as f64 / Rate as f64);
	Some(AudioInfo { secs: Secs, rate: Rate, channels: Channels })

}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
	mpeg1: bool,
	layer: u8,
	bitrate: u32,
	rate: u32,
	mono: bool,
	len: usize,
	samples: u32,
}

fn frame(B: &[u8]) -> Option<Frame> {

	let H = u32::from_be_bytes(B.get(..4)?.try_into().ok()?);
	if H >> 21 != 0x7ff {
		return None;
	}
	let Version = (H >> 19) & 3;
	let Layer = match (H >> 17) & 3 {
		3 => 1,
		2 => 2,
		1 => 3,
		_ => return None,
	};
	let Bi = ((H >> 12) & 15) as usize;
	let Ri = ((H >> 10) & 3) as usize;
	if Version == 1 || Bi == 0 || Bi == 15 || Ri == 3 {
		return None;
	}
	let Mpeg1 = Version == 3;
	const V1: [[u32; 15]; 3] = [
		[0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
		[0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
		[0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
	];
	const V2: [[u32; 15]; 2] = [
		[0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
		[0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
	];
	let Kbps = if Mpeg1 { V1[Layer as usize - 1][Bi] } else { V2[(Layer != 1) as usize][Bi] };
	let Rate = [44100, 48000, 32000][Ri] >> match Version {
		3 => 0,
		2 => 1,
		_ => 2,
	};
	let Samples = match Layer {
		1 => 384,
		3 if !Mpeg1 => 576,
		_ => 1152,
	};
	let Pad = ((H >> 9) & 1) as usize * if Layer == 1 { 4 } else { 1 };
	let Len = (Samples as usize / 8) * Kbps as usize * 1000 / Rate as usize + Pad;
	Some(Frame { mpeg1: Mpeg1, layer: Layer, bitrate: Kbps * 1000, rate: Rate, mono: (H >> 6) & 3 == 3, len: Len, samples: Samples })

}

fn mp3(F: &mut File, Start: u64, Len: u64) -> Option<AudioInfo> {

	let mut Buf = Vec::with_capacity(64 << 10);
	F.seek(SeekFrom::Start(Start)).ok()?;
	F.take(64 << 10).read_to_end(&mut Buf).ok()?;
	let (At, Fr) = (0..Buf.len().saturating_sub(4)).find_map(|I| {
		let Fr = frame(&Buf[I..])?;
		let Next = Buf.get(I + Fr.len..).and_then(frame);
		(Next.is_some_and(|N| N.rate == Fr.rate && N.layer == Fr.layer) || I + Fr.len >= Buf.len()).then_some((I, Fr))
	})?;
	let Side = match (Fr.mpeg1, Fr.mono) {
		(true, false) => 32,
		(true, true) | (false, false) => 17,
		(false, true) => 9,
	};
	let Note = |O: usize| Buf.get(At + O..At + O + 4);
	let Frames = if Fr.layer == 3 && matches!(Note(4 + Side), Some(b"Xing" | b"Info")) {
		let X = At + 4 + Side;
		let Flags = u32::from_be_bytes(Buf.get(X + 4..X + 8)?.try_into().ok()?);
		if Flags & 1 != 0 { Buf.get(X + 8..X + 12).map(|B| u32::from_be_bytes(B.try_into().unwrap_or_default())) } else { None }
	} else if Note(4 + 32) == Some(b"VBRI") {
		let X = At + 4 + 32;
		Buf.get(X + 14..X + 18).map(|B| u32::from_be_bytes(B.try_into().unwrap_or_default()))
	} else {
		None
	};
	let Secs = match Frames {
		Some(N) => N as f64 * Fr.samples as f64 / Fr.rate as f64,
		None => Len.saturating_sub(Start + At as u64) as f64 * 8.0 / Fr.bitrate as f64,
	};
	Some(AudioInfo { secs: Some(Secs), rate: Fr.rate, channels: if Fr.mono { 1 } else { 2 } })

}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Name: &str, Bytes: &[u8]) -> std::path::PathBuf {

		let Dir = std::env::temp_dir().join(format!("fw-props-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join(Name);
		std::fs::write(&P, Bytes).unwrap();
		P

	}

	fn props(Name: &str, Bytes: &[u8]) -> Vec<(&'static str, String)> {

		let P = temp(Name, Bytes);
		let Out = media_props(&P);
		let _ = std::fs::remove_file(&P);
		Out

	}

	#[test]
	fn lengths_and_rates_read_as_explorer_writes_them() {

		assert_eq!(clock(0.0), "00:00:00");
		assert_eq!(clock(3724.6), "01:02:05");
		assert_eq!(khz(44100), "44.1 kHz");
		assert_eq!(khz(48000), "48 kHz");
		assert_eq!(khz(22050), "22.05 kHz");

	}

	#[test]
	fn a_picture_gives_its_size_and_bit_depth() {

		let mut Png = Vec::new();
		image::RgbaImage::new(3, 2).write_to(&mut std::io::Cursor::new(&mut Png), image::ImageFormat::Png).unwrap();
		assert_eq!(props("a.png", &Png), vec![("Boyutlar", "3 × 2".to_string()), ("Bit derinliği", "32".to_string())]);

	}

	fn exif(Little: bool) -> Vec<u8> {

		let W16 = |V: u16| if Little { V.to_le_bytes() } else { V.to_be_bytes() };
		let W32 = |V: u32| if Little { V.to_le_bytes() } else { V.to_be_bytes() };
		let Model = b"Pixel 8\0";
		let Date = b"2024:05:01 14:32:10\0";
		let mut D = Vec::new();
		D.extend_from_slice(if Little { b"II*\0" } else { b"MM\0*" });
		D.extend_from_slice(&W32(8));
		let Ifd0End = 8 + 2 + 2 * 12 + 4;
		let ExifAt = Ifd0End + Model.len();
		D.extend_from_slice(&W16(2));
		D.extend_from_slice(&W16(0x0110));
		D.extend_from_slice(&W16(2));
		D.extend_from_slice(&W32(Model.len() as u32));
		D.extend_from_slice(&W32(Ifd0End as u32));
		D.extend_from_slice(&W16(0x8769));
		D.extend_from_slice(&W16(4));
		D.extend_from_slice(&W32(1));
		D.extend_from_slice(&W32(ExifAt as u32));
		D.extend_from_slice(&W32(0));
		D.extend_from_slice(Model);
		let DateAt = ExifAt + 2 + 12 + 4;
		D.extend_from_slice(&W16(1));
		D.extend_from_slice(&W16(0x9003));
		D.extend_from_slice(&W16(2));
		D.extend_from_slice(&W32(Date.len() as u32));
		D.extend_from_slice(&W32(DateAt as u32));
		D.extend_from_slice(&W32(0));
		D.extend_from_slice(Date);
		D

	}

	#[test]
	fn the_camera_and_the_time_taken_come_from_the_exif_note() {

		for Little in [true, false] {
			assert_eq!(exif_fields(&exif(Little)), (Some("Pixel 8".into()), Some("2024-05-01 14:32".into())), "little = {Little}");
		}
		let Full = exif(true);
		for N in 0..Full.len() {
			let _ = exif_fields(&Full[..N]);
		}
		assert_eq!(exif_fields(b"JFIF"), (None, None));

	}

	#[test]
	fn a_wav_gives_its_length_rate_and_channels() {

		let mut W = b"RIFF\0\0\0\0WAVE".to_vec();
		W.extend_from_slice(b"fmt \x10\0\0\0\x01\0\x02\0");
		W.extend_from_slice(&8000u32.to_le_bytes());
		W.extend_from_slice(&32000u32.to_le_bytes());
		W.extend_from_slice(b"\x04\0\x10\0");
		W.extend_from_slice(b"LIST\x03\0\0\0abc\0");
		W.extend_from_slice(b"data");
		W.extend_from_slice(&64000u32.to_le_bytes());
		W.resize(W.len() + 64000, 0);
		assert_eq!(props("a.wav", &W), vec![("Süre", "00:00:02".into()), ("Örnekleme", "8 kHz".into()), ("Kanal", "2".into())]);

	}

	#[test]
	fn a_flac_gives_its_length_rate_and_channels_after_an_id3_tag() {

		let mut B = b"ID3\x04\0\0\0\0\0\x05hello".to_vec();
		B.extend_from_slice(b"fLaC");
		B.extend_from_slice(&[0x80, 0, 0, 34]);
		let mut Si = [0u8; 34];
		let Rate = 44100u32;
		let Total = 44100u64 * 65;
		Si[10] = (Rate >> 12) as u8;
		Si[11] = (Rate >> 4) as u8;
		Si[12] = ((Rate & 15) << 4) as u8 | (1 << 1);
		Si[13] = 0xf0 | ((Total >> 32) & 15) as u8;
		Si[14..18].copy_from_slice(&(Total as u32).to_be_bytes());
		B.extend_from_slice(&Si);
		assert_eq!(props("a.flac", &B), vec![("Süre", "00:01:05".into()), ("Örnekleme", "44.1 kHz".into()), ("Kanal", "2".into())]);

	}

	fn mp3_frames(N: usize, First: Option<&[u8]>) -> Vec<u8> {

		let mut Out = b"ID3\x03\0\0\0\0\0\x0a0123456789".to_vec();
		for I in 0..N {
			let mut F = vec![0u8; 417];
			F[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
			if I == 0
				&& let Some(Note) = First
			{
				F[4 + 32..4 + 32 + Note.len()].copy_from_slice(Note);
			}
			Out.extend_from_slice(&F);
		}
		Out

	}

	#[test]
	fn an_mp3_of_a_constant_rate_takes_its_length_from_its_size() {

		assert_eq!(frame(&[0xff, 0xfb, 0x90, 0x00]).map(|f| f.len), Some(417));
		let B = mp3_frames(300, None);
		assert_eq!(props("a.mp3", &B), vec![("Süre", "00:00:08".into()), ("Örnekleme", "44.1 kHz".into()), ("Kanal", "2".into())]);

	}

	#[test]
	fn an_mp3_with_a_xing_note_takes_its_length_from_the_frame_count() {

		let mut Note = b"Xing".to_vec();
		Note.extend_from_slice(&1u32.to_be_bytes());
		Note.extend_from_slice(&2000u32.to_be_bytes());
		let B = mp3_frames(3, Some(&Note));
		assert_eq!(props("v.mp3", &B)[0], ("Süre", "00:00:52".into()));

	}

	#[test]
	fn a_file_that_is_neither_gives_nothing() {

		assert!(props("notes.txt", b"just some words, not a picture or a sound").is_empty());
		assert!(props("empty.mp3", b"").is_empty());
		assert!(props("noise.mp3", &[0xffu8; 5000]).is_empty());

	}

	#[test]
	fn a_named_pipe_is_never_waited_on() {

		let Dir = std::env::temp_dir().join(format!("fw-props-fifo-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("song.mp3");
		let C = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(P.as_os_str())).unwrap();
		assert_eq!(unsafe { libc::mkfifo(C.as_ptr(), 0o600) }, 0);
		let Out = media_props(&P);
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(Out.is_empty());

	}
}
