use std::f64::consts::PI;

pub const HALF_WIDTH: usize = 16;

fn sinc(X: f64) -> f64 {
	if X.abs() < 1e-12 { 1.0 } else { (PI * X).sin() / (PI * X) }
}

fn window(X: f64) -> f64 {

	if X.abs() >= 1.0 {
		return 0.0;
	}
	let P = PI * (X + 1.0);
	0.35875 - 0.48829 * P.cos() + 0.14128 * (2.0 * P).cos() - 0.01168 * (3.0 * P).cos()

}

pub struct Resampler {
	channels: usize,
	step: f64,
	half: f64,
	table: Vec<f32>,
	buf: Vec<f32>,
	pos: f64,
}

impl Resampler {
	pub fn new(InRate: u32, OutRate: u32, Channels: usize) -> Self {

		let Ratio = OutRate as f64 / InRate as f64;
		let Fc = if Ratio < 1.0 { Ratio * 0.97 } else { 1.0 };
		let Half = HALF_WIDTH as f64 / Fc;
		let N = (Half * 512usize as f64).ceil() as usize + 2;
		let Table = (0..N)
			.map(|I| {
				let X = I as f64 / 512usize as f64;
				(Fc * sinc(Fc * X) * window(X / Half)) as f32
			})
			.collect();
		Resampler { channels: Channels, step: InRate as f64 / OutRate as f64, half: Half, table: Table, buf: Vec::new(), pos: 0.0 }

	}

	pub fn is_identity(&self) -> bool {
		(self.step - 1.0).abs() < 1e-12
	}

	fn kernel(&self, X: f64) -> f32 {

		let F = X.abs() * 512usize as f64;
		let I = F as usize;
		match (self.table.get(I), self.table.get(I + 1)) {
			(Some(A), Some(B)) => A + (B - A) * (F - I as f64) as f32,
			_ => 0.0,
		}

	}

	pub fn process(&mut self, Input: &[f32], Out: &mut Vec<f32>) {

		if self.is_identity() {
			Out.extend_from_slice(Input);
			return;
		}
		let Ch = self.channels;
		self.buf.extend_from_slice(Input);
		let Frames = self.buf.len() / Ch;
		let mut Acc = vec![0f32; Ch];
		while Frames > 0 && self.pos + self.half < Frames as f64 {
			let Lo = (self.pos - self.half).ceil().max(0.0) as usize;
			let Hi = ((self.pos + self.half).floor() as usize).min(Frames - 1);
			Acc.iter_mut().for_each(|A| *A = 0.0);
			for I in Lo..=Hi {
				let K = self.kernel(self.pos - I as f64);
				let Base = I * Ch;
				for C in 0..Ch {
					Acc[C] += K * self.buf[Base + C];
				}
			}
			Out.extend_from_slice(&Acc);
			self.pos += self.step;
		}
		let KeepFrom = (self.pos - self.half).floor().max(0.0) as usize;
		if KeepFrom > 0 {
			self.buf.drain(..KeepFrom * Ch);
			self.pos -= KeepFrom as f64;
		}

	}

	pub fn finish(&mut self, Out: &mut Vec<f32>) {

		if self.is_identity() {
			return;
		}
		let Pad = vec![0f32; (self.half.ceil() as usize + 1) * self.channels];
		self.process(&Pad, Out);
		self.reset();

	}

	pub fn reset(&mut self) {

		self.buf.clear();
		self.pos = 0.0;

	}
}

pub fn map_channels(Input: &[f32], From: usize, To: usize, Out: &mut Vec<f32>) {

	if From == To {
		Out.extend_from_slice(Input);
		return;
	}
	Out.reserve(Input.len() / From * To);
	const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
	for F in Input.chunks_exact(From) {
		match (From, To) {
			(1, _) => {
				Out.push(F[0]);
				if To > 1 {
					Out.push(F[0]);
				}
				Out.extend(std::iter::repeat_n(0.0, To.saturating_sub(2)));
			}
			(_, 1) => Out.push(F.iter().sum::<f32>() / From as f32),
			(6, 2) => {
				let G = 1.0 / (1.0 + 2.0 * H);
				Out.push((F[0] + H * F[2] + H * F[4]) * G);
				Out.push((F[1] + H * F[2] + H * F[5]) * G);
			}
			(8, 2) => {
				let G = 1.0 / (1.0 + 3.0 * H);
				Out.push((F[0] + H * F[2] + H * F[4] + H * F[6]) * G);
				Out.push((F[1] + H * F[2] + H * F[5] + H * F[7]) * G);
			}
			_ => {
				for C in 0..To {
					Out.push(if C < From { F[C] } else { 0.0 });
				}
			}
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn sine(Rate: u32, Freq: f64, Secs: f64, Amp: f64) -> Vec<f32> {
		(0..(Rate as f64 * Secs) as usize).map(|I| (Amp * (2.0 * PI * Freq * I as f64 / Rate as f64).sin()) as f32).collect()
	}

	fn frequency(X: &[f32], Rate: u32) -> f64 {

		let (A, B) = (X.len() / 10, X.len() * 9 / 10);
		let mut First = None;
		let mut Last = 0.0;
		let mut N = 0;
		for I in A..B - 1 {
			if X[I] < 0.0 && X[I + 1] >= 0.0 {
				let T = I as f64 + (-X[I] as f64) / (X[I + 1] - X[I]) as f64;
				First.get_or_insert(T);
				Last = T;
				N += 1;
			}
		}
		(N - 1) as f64 * Rate as f64 / (Last - First.unwrap())

	}

	fn rms(X: &[f32]) -> f64 {

		let (A, B) = (X.len() / 10, X.len() * 9 / 10);
		(X[A..B].iter().map(|&V| (V as f64).powi(2)).sum::<f64>() / (B - A) as f64).sqrt()

	}

	#[test]
	fn sine_keeps_frequency_and_level() {
		for (Ir, Or) in [(44100u32, 48000u32), (48000, 44100), (96000, 48000), (22050, 48000)] {
			let Input = sine(Ir, 1000.0, 1.0, 0.5);
			let mut R = Resampler::new(Ir, Or, 1);
			let mut Out = Vec::new();
			for C in Input.chunks(1237) {
				R.process(C, &mut Out);
			}
			R.finish(&mut Out);
			let F = frequency(&Out, Or);
			let Db = 20.0 * (rms(&Out) / (0.5 / 2f64.sqrt())).log10();
			println!("{Ir} -> {Or}: {F:.3} Hz, level {Db:+.4} dB, {} frames", Out.len());
			assert!((F - 1000.0).abs() < 0.5, "{F}");
			assert!(Db.abs() < 0.1, "{Db}");
			assert!((Out.len() as f64 - Or as f64).abs() < 40.0);
		}
	}

	#[test]
	fn above_nyquist_is_removed_when_downsampling() {

		let Input = sine(96000, 30000.0, 0.5, 0.5);
		let mut R = Resampler::new(96000, 48000, 1);
		let mut Out = Vec::new();
		R.process(&Input, &mut Out);
		let Db = 20.0 * (rms(&Out) / (0.5 / 2f64.sqrt())).log10();
		assert!(Db < -60.0, "{Db}");

	}

	#[test]
	fn channel_maps() {

		let mut O = Vec::new();
		map_channels(&[1.0, 2.0], 1, 2, &mut O);
		assert_eq!(O, [1.0, 1.0, 2.0, 2.0]);
		O.clear();
		map_channels(&[1.0, 3.0], 2, 1, &mut O);
		assert_eq!(O, [2.0]);
		O.clear();
		map_channels(&[1.0; 6], 6, 2, &mut O);
		assert!(O.iter().all(|&x| x <= 1.0001 && x > 0.5), "{O:?}");
		O.clear();
		map_channels(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 6, 2, &mut O);
		assert!((O[0] - O[1]).abs() < 1e-6 && O[0] > 0.2);

	}
}
