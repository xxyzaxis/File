use std::path::{Path, PathBuf};

use fw_convert::mp3::Mp3Encoder;
use fw_player::open;

fn file(Name: &str) -> PathBuf {

	let Dir = std::env::temp_dir().join(format!("fw-player-mp3-{}", std::process::id()));
	std::fs::create_dir_all(&Dir).unwrap();
	Dir.join(Name)

}

fn write_mp3(path: &Path, Rate: u32, Kbps: u32, Channels: &[&[f32]]) {

	let mut E = Mp3Encoder::new(Rate, Channels.len(), Kbps).unwrap();
	let mut Bytes = E.encode(Channels);
	Bytes.extend(E.finish());
	let Info = E.info();
	Bytes[..Info.len()].copy_from_slice(&Info);
	std::fs::write(path, Bytes).unwrap();

}

fn decoded(path: &Path) -> (u32, Vec<Vec<f32>>) {

	let M = open(path).unwrap_or_else(|E| panic!("{}: {E:#}", path.display()));
	let S = &M.info().audio_streams[0];
	let (Rate, Ch) = (S.sample_rate, S.channels as usize);
	let N = (M.duration() * f64::from(Rate)).round() as usize;
	let Inter = M.audio(0, N, Rate).unwrap();
	(Rate, (0..Ch).map(|C| (0..N).map(|I| Inter[I * Ch + C]).collect()).collect())

}

fn snr(Want: &[f32], Got: &[f32], From: usize, To: usize) -> f64 {

	let Signal: f64 = Want[From..To].iter().map(|&V| f64::from(V).powi(2)).sum();
	let Noise: f64 = (From..To).map(|I| (f64::from(Got[I]) - f64::from(Want[I])).powi(2)).sum();
	10.0 * (Signal / Noise.max(1e-12)).log10()

}

#[test]
fn a_tone_comes_back_whole_at_its_level_and_in_its_place() {

	let Rate = 44_100;
	let Tone = |Hz: f32| -> Vec<f32> { (0..Rate as usize).map(|I| (I as f32 * Hz * std::f32::consts::TAU / Rate as f32).sin() * 0.4).collect() };
	let (Left, Right) = (Tone(440.0), Tone(660.0));
	let path = file("tone.mp3");
	write_mp3(&path, Rate, 256, &[&Left, &Right]);
	let (GotRate, Back) = decoded(&path);
	assert_eq!((GotRate, Back.len()), (Rate, 2));
	assert_eq!(Back[0].len(), Left.len(), "the length");
	for (C, Want) in [&Left, &Right].into_iter().enumerate() {
		let Db = snr(Want, &Back[C], 10_000, 14_000);
		assert!(Db > 40.0, "channel {C}: {Db:.1} dB");
	}
	let _ = std::fs::remove_file(&path);

}

#[test]
fn an_attack_is_not_heard_ahead_of_itself() {

	let (Rate, At) = (44_100, 22_050);
	let mut Seed = 0x2545_f491u32;
	let Burst: Vec<f32> = (0..Rate as usize)
		.map(|I| {
			Seed ^= Seed << 13;
			Seed ^= Seed >> 17;
			Seed ^= Seed << 5;
			if (At..At + 4410).contains(&I) { (Seed as f32 / u32::MAX as f32 - 0.5) * 0.5 } else { 0.0 }
		})
		.collect();
	let path = file("burst.mp3");
	write_mp3(&path, Rate, 128, &[&Burst, &Burst]);
	let (_, Back) = decoded(&path);
	let Power = |S: &[f32], From: usize, To: usize| S[From..To].iter().map(|&V| f64::from(V).powi(2)).sum::<f64>() / (To - From) as f64;
	let Loud = Power(&Burst, At, At + 4410);
	let Ahead = Power(&Back[0], At - 1000, At - 300);
	let Db = 10.0 * (Ahead.max(1e-12) / Loud).log10();
	assert!(Db < -50.0, "the noise ahead of the attack is {Db:.1} dB under it");
	let _ = std::fs::remove_file(&path);

}
