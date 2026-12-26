pub fn notify() {

	use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
	let Name = crate::wide::wide("Notification.Default");
	unsafe {
		let _ = PlaySoundW(windows::core::PCWSTR(Name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
	}

}

pub fn error() {

	use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
	let Name = crate::wide::wide("SystemHand");
	unsafe {
		let _ = PlaySoundW(windows::core::PCWSTR(Name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
	}

}

pub fn default_beep() {

	if std::env::var_os("FOLDWICK_MUTE").is_some() {
		return;
	}
	use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT, SND_SYSTEM};
	let Name = crate::wide::wide(".Default");
	unsafe {
		let _ = PlaySoundW(windows::core::PCWSTR(Name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM);
	}

}

pub fn shutter() {

	if std::env::var_os("FOLDWICK_MUTE").is_some() {
		return;
	}
	use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
	static WAV: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
	let Wav = WAV.get_or_init(shutter_wav);
	unsafe {
		let _ = PlaySoundW(windows::core::PCWSTR(Wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
	}

}

pub(crate) fn shutter_wav() -> Vec<u8> {

	let Len = (22_050u32 as f32 * 0.22) as usize;
	let mut Samples = Vec::with_capacity(Len);
	for I in 0..Len {
		let T = I as f32 / 22_050u32 as f32;
		let Tau = std::f32::consts::TAU;
		let mut V = if T < 0.09 { (Tau * 1320.0 * T).sin() * (-T / 0.03).exp() } else { 0.0 };
		let T2 = T - 0.07;
		if T2 >= 0.0 {
			V += (Tau * 1760.0 * T2).sin() * (-T2 / 0.05).exp();
		}
		V *= (T * 400.0).min(1.0);
		Samples.push((V * 0.45 * i16::MAX as f32) as i16);
	}
	let Data = Samples.len() as u32 * 2;
	let mut W = Vec::with_capacity(44 + Data as usize);
	W.extend_from_slice(b"RIFF");
	W.extend_from_slice(&(36 + Data).to_le_bytes());
	W.extend_from_slice(b"WAVEfmt ");
	W.extend_from_slice(&16u32.to_le_bytes());
	W.extend_from_slice(&1u16.to_le_bytes());
	W.extend_from_slice(&1u16.to_le_bytes());
	W.extend_from_slice(&22_050u32.to_le_bytes());
	W.extend_from_slice(&(22_050u32 * 2).to_le_bytes());
	W.extend_from_slice(&2u16.to_le_bytes());
	W.extend_from_slice(&16u16.to_le_bytes());
	W.extend_from_slice(b"data");
	W.extend_from_slice(&Data.to_le_bytes());
	for S in Samples {
		W.extend_from_slice(&S.to_le_bytes());
	}
	W

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_shutter_is_a_short_valid_wav() {

		let W = super::shutter_wav();
		assert_eq!(&W[..4], b"RIFF");
		assert_eq!(&W[8..16], b"WAVEfmt ");
		let Data = u32::from_le_bytes(W[40..44].try_into().unwrap()) as usize;
		assert_eq!(W.len(), 44 + Data, "the header's sizes match the samples");
		let Secs = Data as f32 / 2.0 / 22_050.0;
		assert!((0.1..0.3).contains(&Secs), "about a fifth of a second: {Secs}");
		let Loudest = W[44..].chunks_exact(2).map(|C| i16::from_le_bytes([C[0], C[1]]).unsigned_abs()).max().unwrap();
		assert!(Loudest > 1000 && Loudest < i16::MAX as u16, "audible and not clipped: {Loudest}");

	}
}
