use std::path::Path;

use crate::source::{Media, open};

#[derive(Clone, Debug, PartialEq)]
pub struct Wave {
	pub peaks: Vec<f32>,
	pub seconds: f64,
}

pub fn wave(path: &Path, Count: usize) -> Option<Wave> {

	let media = open(path).ok()?;
	let Rate = media.info().audio()?.sample_rate;
	let Total = (media.duration() * f64::from(Rate)) as usize;
	if Total == 0 || Count == 0 {
		return None;
	}
	let mut Out = vec![0.0f32; Count];
	if media.duration() <= 20.0f64 {
		read_whole(&media, Rate, Total, &mut Out)?;
	} else {
		read_stretches(&media, Rate, Total, &mut Out)?;
	}
	scale_to_loudest(&mut Out);
	Some(Wave { peaks: Out, seconds: media.duration() })

}

fn read_whole(media: &Media, Rate: u32, Total: usize, Out: &mut [f32]) -> Option<()> {

	let Count = Out.len();
	let mut At = 0;
	while At < Total {
		let Want = 8192usize.min(Total - At);
		let Samples = media.audio(At as i64, Want, Rate).ok()?;
		let Channels = (Samples.len() / Want).max(1);
		for (I, Frame) in Samples.chunks(Channels).enumerate() {
			let Bin = ((At + I) * Count / Total).min(Count - 1);
			Out[Bin] = Out[Bin].max(loudest(Frame));
		}
		At += Want;
	}
	Some(())

}

fn read_stretches(media: &Media, Rate: u32, Total: usize, Out: &mut [f32]) -> Option<()> {

	let Step = (Total / Out.len()).max(1);
	for (I, Value) in Out.iter_mut().enumerate() {
		let Samples = media.audio((I * Step) as i64, Step.min(2048usize), Rate).ok()?;
		*Value = loudest(&Samples);
	}
	Some(())

}

fn loudest(Samples: &[f32]) -> f32 {
	Samples.iter().map(|S| S.abs()).filter(|S| S.is_finite()).fold(0.0, f32::max)
}

fn scale_to_loudest(Values: &mut [f32]) {

	let Top = loudest(Values);
	if Top > 0.0 {
		Values.iter_mut().for_each(|V| *V /= Top);
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn wav(Name: &str, Rate: u32, Samples: &[i16]) -> std::path::PathBuf {

		let Data = (Samples.len() * 2) as u32;
		let mut B = Vec::new();
		B.extend(b"RIFF");
		B.extend((36 + Data).to_le_bytes());
		B.extend(b"WAVEfmt ");
		B.extend(16u32.to_le_bytes());
		B.extend(1u16.to_le_bytes());
		B.extend(1u16.to_le_bytes());
		B.extend(Rate.to_le_bytes());
		B.extend((Rate * 2).to_le_bytes());
		B.extend(2u16.to_le_bytes());
		B.extend(16u16.to_le_bytes());
		B.extend(b"data");
		B.extend(Data.to_le_bytes());
		Samples.iter().for_each(|S| B.extend(S.to_le_bytes()));
		let path = std::env::temp_dir().join(format!("fw-peaks-{}-{Name}.wav", std::process::id()));
		std::fs::write(&path, B).unwrap();
		path

	}

	#[test]
	fn a_short_click_is_found_where_it_is() {

		let mut Samples = vec![0i16; 9600];
		Samples[7200] = 16000;
		let path = wav("click", 48000, &Samples);
		let Got = wave(&path, 100).unwrap().peaks;
		let _ = std::fs::remove_file(&path);
		assert_eq!(Got.len(), 100);
		assert_eq!(Got[75], 1.0, "scaled to the loudest");
		assert!(Got[..70].iter().chain(&Got[80..]).all(|v| *v == 0.0), "{Got:?}");

	}

	#[test]
	fn a_long_sound_keeps_its_quiet_half() {

		let Samples: Vec<i16> = (0..8000 * 24).map(|I| if I < 8000 * 12 { 2000 } else { 20000 }).collect();
		let path = wav("long", 8000, &Samples);
		let Got = wave(&path, 50).unwrap().peaks;
		let _ = std::fs::remove_file(&path);
		assert!(Got[10] < 0.2 && Got[40] > 0.9, "{Got:?}");

	}

	#[test]
	fn silence_is_flat_and_a_text_file_has_no_wave() {

		let path = wav("silence", 8000, &[0; 800]);
		assert_eq!(wave(&path, 10).unwrap().peaks, vec![0.0; 10]);
		std::fs::write(&path, b"no sound here").unwrap();
		assert!(wave(&path, 10).is_none());
		let _ = std::fs::remove_file(&path);

	}

	#[test]
	#[ignore]
	fn a_folder_of_sounds() {

		use std::sync::Mutex;
		use std::sync::atomic::{AtomicUsize, Ordering};
		let mut Dirs = vec![std::path::PathBuf::from(std::env::var("FW_SOUNDS").expect("FW_SOUNDS names a folder"))];
		let mut Files = Vec::new();
		while let Some(Dir) = Dirs.pop() {
			for path in std::fs::read_dir(&Dir).into_iter().flatten().flatten().map(|E| E.path()) {
				let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
				if path.is_dir() {
					Dirs.push(path);
				} else if ["mp3", "wav", "ogg", "flac", "m4a", "aif", "aiff", "opus"].contains(&Ext.as_str()) {
					Files.push(path);
				}
			}
		}
		let Step = (Files.len() / 7 + 1..).find(|S| (2..=*S).all(|D| S % D != 0 || Files.len() % D != 0)).unwrap();
		let (Next, Done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
		let Start = std::time::Instant::now();
		std::thread::scope(|Scope| {
			for _ in 0..4 {
				Scope.spawn(|| {
					while Start.elapsed().as_secs() < 50 {
						let I = Next.fetch_add(1, Ordering::Relaxed);
						if I >= Files.len() {
							return;
						}
						let path = &Files[I * Step % Files.len()];
						let Began = std::time::Instant::now();
						let Found = wave(path, 150).is_some();
						Done.lock().unwrap().push((Began.elapsed().as_millis(), Found, path));
					}
				});
			}
		});
		let mut Done = Done.into_inner().unwrap();
		Done.sort();
		let Failed: Vec<_> = Done.iter().filter(|D| !D.1).collect();
		println!("{} of {} files, {} without a wave", Done.len(), Files.len(), Failed.len());
		Failed.iter().take(12).for_each(|D| println!("no wave: {} ({:?})", D.2.display(), open(D.2).err()));
		for Ext in ["mp3", "wav"] {
			let Times: Vec<u128> = Done.iter().filter(|D| D.2.extension().is_some_and(|E| E.eq_ignore_ascii_case(Ext))).map(|D| D.0).collect();
			println!("{Ext}: {} files, median {:?} ms, 95% {:?} ms, slowest {:?} ms", Times.len(), Times.get(Times.len() / 2), Times.get(Times.len() * 95 / 100), Times.last());
		}
		Done.iter().rev().take(5).for_each(|D| println!("{} ms {}", D.0, D.2.display()));

	}
}
