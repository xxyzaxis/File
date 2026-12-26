#![cfg(windows)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use rustdecoder::VideoDecoder;
use rustdecoder::player::{FakeTime, Player};
use rustdecoder::present::{Colorimetry, Converter, Params};

fn clip() -> Option<std::path::PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	Some(make_clip("m10_open.mp4", "yuv420p10le", "bframes=6:b-pyramid=1:keyint=24:min-keyint=24:open-gop=1:ref=5", true))

}

fn clip_h264() -> Option<std::path::PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	Some(make_h264_clip("p_h264_gop24.mp4", "bframes=3:b-pyramid=normal:keyint=24:min-keyint=24:ref=4:scenecut=0", true))

}

fn open_player(P: &Path, Ring: usize, Time: Arc<FakeTime>) -> Option<Player> {
	match Player::open_with(P, Ring, Time) {
		Ok(P) => Some(P),
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			None
		}
		Err(E) => panic!("open: {E}"),
	}
}

fn linear(P: &Path) -> Vec<(i64, u32)> {

	let mut Dec = VideoDecoder::open(P).unwrap();
	let Info = Dec.info().clone();
	let mut Conv = Converter::new(&Dec.gpu().device, &Dec.gpu().context).unwrap();
	let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: 0, flip: false };
	let T = Conv.create_target(Info.width, Info.height).unwrap();
	let mut V = Vec::new();
	while let Some(F) = Dec.next_frame().unwrap() {
		Conv.convert(&rustdecoder::present::Source::from_frame(&F), &Params, &T).unwrap();
		V.push((F.pts, crc32fast::hash(&Conv.read_rgba(&T).unwrap())));
	}
	V

}

fn plays_in_order_without_extra_repeats(Clip: std::path::PathBuf) {

	let Time = Arc::new(FakeTime::new());
	let Some(mut Pl) = open_player(&Clip, 6, Time.clone()) else { return };
	let All = linear(&Clip);
	let Ts = Pl.info().timescale as f64;
	let (Start, _) = Pl.range();
	let mut Shown: Vec<(u64, f64)> = Vec::new();
	Pl.clock.start(Start);
	let mut Polls = 0;
	while !Pl.finished() || Polls < 3 {
		let Now = Pl.clock.time();
		assert!(Pl.wait_ahead(Now, Duration::from_secs(60)), "decoder stalled at {Now}");
		if let Some(F) = Pl.frame_now() {
			assert!(F.pts <= Now + 1e-9, "a picture from the future: pts {} at {Now}", F.pts);
			Shown.push((F.serial, F.pts));
		}
		Time.advance(1.0 / 60.0);
		Polls += 1;
		if Polls > 1000 {
			break;
		}
		if Pl.finished() && Now > All.last().unwrap().0 as f64 / Ts + 1.0 / 30.0 {
			break;
		}
	}
	let mut Distinct: Vec<(u64, f64, usize)> = Vec::new();
	for (S, P) in &Shown {
		match Distinct.last_mut() {
			Some(L) if L.0 == *S => L.2 += 1,
			_ => Distinct.push((*S, *P, 1)),
		}
	}
	let Want: Vec<f64> = All.iter().map(|(P, _)| *P as f64 / Ts).collect();
	let Got: Vec<f64> = Distinct.iter().map(|D| D.1).collect();
	assert_eq!(Got.len(), Want.len(), "pictures shown");
	for (G, W) in Got.iter().zip(&Want) {
		assert!((G - W).abs() < 1e-9, "order: {G} vs {W}");
	}
	assert!(Want.windows(2).all(|W| W[0] < W[1]));
	for D in &Distinct[..Distinct.len() - 1] {
		assert_eq!(D.2, 2, "picture at {} shown for {} polls", D.1, D.2);
	}
	let St = Pl.stats();
	eprintln!("{} pictures in order, each on show for 2 polls; stats {St:?}", Distinct.len());
	assert_eq!((St.dropped, St.late), (0, 0));
	assert_eq!(St.shown as usize, Want.len());

}

fn slow_polling_drops_and_never_goes_back(Clip: std::path::PathBuf) {

	let Time = Arc::new(FakeTime::new());
	let Some(mut Pl) = open_player(&Clip, 6, Time.clone()) else { return };
	let (Start, End) = Pl.range();
	Pl.clock.start(Start);
	let mut Last = f64::MIN;
	let mut N = 0;
	while Pl.clock.time() < End - 0.2 {
		let Now = Pl.clock.time();
		assert!(Pl.wait_ahead(Now, Duration::from_secs(60)));
		let F = Pl.frame_now().expect("a picture");
		assert!(F.pts <= Now + 1e-9 && F.pts > Last, "pts {} after {Last} at {Now}", F.pts);
		assert!(Now - F.pts < 1.0 / 30.0 + 1e-9, "picture {} behind at {Now}", F.pts);
		Last = F.pts;
		N += 1;
		Time.advance(0.1);
	}
	let St = Pl.stats();
	eprintln!("10 Hz polling: {N} shown, {} dropped, {} late", St.dropped, St.late);
	assert_eq!(St.shown as usize, N);
	assert!(St.dropped as usize >= N * 2 - 3 && St.dropped as usize <= N * 2 + 3, "{St:?}");
	assert_eq!(St.late, 0);

}

fn decode_ahead_stays_in_the_ring(Clip: std::path::PathBuf) {
	for Ring in [3usize, 4, 8] {
		let Time = Arc::new(FakeTime::new());
		let Some(mut Pl) = open_player(&Clip, Ring, Time.clone()) else { return };
		let T0 = std::time::Instant::now();
		while Pl.in_flight() < Ring && T0.elapsed() < Duration::from_secs(20) {
			std::thread::sleep(Duration::from_millis(5));
		}
		std::thread::sleep(Duration::from_millis(300));
		Pl.wait_ahead(0.0, Duration::from_millis(1));
		assert_eq!(Pl.error(), None);
		let St = Pl.stats();
		eprintln!("ring {Ring}: idle decode ahead {} slots, {} pictures decoded", Pl.in_flight(), St.decoded);
		assert_eq!(Pl.in_flight(), Ring);
		assert_eq!(St.max_in_flight, Ring);
		assert!(St.decoded as usize <= Ring + 20, "decoder ran on without room: {}", St.decoded);
		let (Start, End) = Pl.range();
		Pl.clock.start(Start);
		while Pl.clock.time() < End {
			let Now = Pl.clock.time();
			Pl.wait_ahead(Now, Duration::from_secs(60));
			Pl.frame_now();
			assert!(Pl.in_flight() <= Ring);
			Time.advance(1.0 / 120.0);
		}
		assert!(Pl.stats().max_in_flight <= Ring);
	}
}

fn seek_lands_on_the_right_picture(Clip: std::path::PathBuf) {

	let All = linear(&Clip);
	let Time = Arc::new(FakeTime::new());
	let Some(mut Pl) = open_player(&Clip, 5, Time.clone()) else { return };
	let Ts = Pl.info().timescale as f64;
	let Info = Pl.info().clone();
	let mut Conv = Converter::new(Pl.device(), Pl.context()).unwrap();
	let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: 0, flip: false };
	let Target = Conv.create_target(Info.width, Info.height).unwrap();
	let (Start, End) = Pl.range();
	let Step = 1.0 / Info.frame_rate;
	let mut Targets = vec![Start, Start + 0.5 * Step, 1.0, 1.0 + 0.4 * Step, 23.0 * Step, 24.0 * Step, 24.0 * Step - 1e-4, 25.0 * Step, 47.5 * Step, 48.0 * Step, 49.0 * Step, 50.3 * Step, 71.0 * Step, 72.0 * Step, 73.0 * Step, 2.9, End + 5.0, -3.0, 0.31];
	Targets.extend((0..12).map(|I| (I * 7 % 90) as f64 * Step + 0.003));
	let mut Checked = 0;
	for T in Targets {
		let TClamped = T.clamp(Start, End);
		let Ticks = (TClamped * Ts + 1e-6).floor() as i64;
		let Want = All.iter().filter(|(P, _)| *P <= Ticks).max_by_key(|(P, _)| *P).copied().unwrap_or_else(|| *All.iter().min_by_key(|(P, _)| *P).unwrap());
		Pl.seek(T);
		assert!((Pl.clock.time() - TClamped).abs() < 1e-9);
		assert!(Pl.wait_ahead(TClamped, Duration::from_secs(60)), "no picture after seek to {T}");
		let F = Pl.frame_for(TClamped).unwrap_or_else(|| panic!("no picture for seek to {T}"));
		let Got = (F.pts * Ts).round() as i64;
		assert_eq!(Got, Want.0, "seek to {T:.4} s: got pts {Got}, expected {}", Want.0);
		Conv.convert(&F.source(), &Params, &Target).unwrap();
		let Crc = crc32fast::hash(&Conv.read_rgba(&Target).unwrap());
		assert_eq!(Crc, Want.1, "seek to {T:.4} s: pixels of pts {Got} differ from the linear decode");
		let Next = Pl.frame_for(TClamped + 1.5 * Step);
		if let Some(N) = Next {
			assert!(N.pts > F.pts || N.serial == F.serial);
		}
		Checked += 1;
	}
	let St = Pl.stats();
	eprintln!("{Checked} seeks landed on the right picture with the right pixels; stats {St:?}");
	assert!(St.skipped_by_seek > 0);
	assert!(St.max_in_flight <= 5);

}

fn seek_then_play_on(Clip: std::path::PathBuf) {

	let All = linear(&Clip);
	let Time = Arc::new(FakeTime::new());
	let Some(mut Pl) = open_player(&Clip, 5, Time.clone()) else { return };
	let Ts = Pl.info().timescale as f64;
	Pl.clock.start(0.0);
	Pl.seek(1.5);
	let mut Seen = Vec::new();
	for _ in 0..60 {
		let Now = Pl.clock.time();
		assert!(Pl.wait_ahead(Now, Duration::from_secs(60)));
		if let Some(F) = Pl.frame_now()
			&& Seen.last().is_none_or(|L| *L != F.serial)
		{
			Seen.push(F.serial);
			let Want = All.iter().filter(|(P, _)| (*P as f64 / Ts) <= Now + 1e-9).max_by_key(|(P, _)| *P).unwrap();
			assert_eq!((F.pts * Ts).round() as i64, Want.0, "at {Now}");
		}
		Time.advance(1.0 / 60.0);
	}
	assert!(Seen.len() >= 25);

}

macro_rules! both {
	($($name:ident),*) => {
		mod hevc {
			use super::*;
			$(#[test] fn $name() { if let Some(c) = clip() { super::$name(c) } })*
		}
		mod h264 {
			use super::*;
			$(#[test] fn $name() { if let Some(c) = clip_h264() { super::$name(c) } })*
		}
	};
}

both!(plays_in_order_without_extra_repeats, slow_polling_drops_and_never_goes_back, decode_ahead_stays_in_the_ring, seek_lands_on_the_right_picture, seek_then_play_on);

fn clip_prores() -> Option<std::path::PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join("p_prores_hq.mov");
	if !Out.exists() {
		let Tmp = Out.with_file_name("part-p_prores_hq.mov");
		let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
		let Status = std::process::Command::new("ffmpeg")
			.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "3", "-vf", "noise=alls=6:allf=t"])
			.args(["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le", "-f", "mov"])
			.arg(&Tmp)
			.status()
			.expect("ffmpeg");
		assert!(Status.success(), "ffmpeg could not make the ProRes clip");
		if std::fs::rename(&Tmp, &Out).is_err() {
			let _ = std::fs::remove_file(&Tmp);
			assert!(Out.exists(), "could not put {} in place", Out.display());
		}
	}
	Some(Out)

}

mod prores {
	use super::*;
	#[test]
	fn plays_in_order_without_extra_repeats() {
		if let Some(C) = clip_prores() {
			super::plays_in_order_without_extra_repeats(C)
		}
	}
	#[test]
	fn slow_polling_drops_and_never_goes_back() {
		if let Some(C) = clip_prores() {
			super::slow_polling_drops_and_never_goes_back(C)
		}
	}
	#[test]
	fn decode_ahead_stays_in_the_ring() {
		if let Some(C) = clip_prores() {
			super::decode_ahead_stays_in_the_ring(C)
		}
	}
	#[test]
	fn seek_lands_on_the_right_picture() {
		if let Some(C) = clip_prores() {
			super::seek_lands_on_the_right_picture(C)
		}
	}
	#[test]
	fn seek_then_play_on() {
		if let Some(C) = clip_prores() {
			super::seek_then_play_on(C)
		}
	}
}

fn clip_dnxhr() -> Option<std::path::PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join("p_dnxhr_hq.mov");
	if !Out.exists() {
		let Tmp = Out.with_file_name("part-p_dnxhr_hq.mov");
		let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
		let Status = std::process::Command::new("ffmpeg")
			.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "3", "-vf", "noise=alls=6:allf=t"])
			.args(["-c:v", "dnxhd", "-profile:v", "dnxhr_hq", "-pix_fmt", "yuv422p", "-f", "mov"])
			.arg(&Tmp)
			.status()
			.expect("ffmpeg");
		assert!(Status.success(), "ffmpeg could not make the DNxHR clip");
		if std::fs::rename(&Tmp, &Out).is_err() {
			let _ = std::fs::remove_file(&Tmp);
			assert!(Out.exists(), "could not put {} in place", Out.display());
		}
	}
	Some(Out)

}

mod dnxhr {
	use super::*;
	#[test]
	fn plays_in_order_without_extra_repeats() {
		if let Some(C) = clip_dnxhr() {
			super::plays_in_order_without_extra_repeats(C)
		}
	}
	#[test]
	fn slow_polling_drops_and_never_goes_back() {
		if let Some(C) = clip_dnxhr() {
			super::slow_polling_drops_and_never_goes_back(C)
		}
	}
	#[test]
	fn decode_ahead_stays_in_the_ring() {
		if let Some(C) = clip_dnxhr() {
			super::decode_ahead_stays_in_the_ring(C)
		}
	}
	#[test]
	fn seek_lands_on_the_right_picture() {
		if let Some(C) = clip_dnxhr() {
			super::seek_lands_on_the_right_picture(C)
		}
	}
	#[test]
	fn seek_then_play_on() {
		if let Some(C) = clip_dnxhr() {
			super::seek_then_play_on(C)
		}
	}
}
