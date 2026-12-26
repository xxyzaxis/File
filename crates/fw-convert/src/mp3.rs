use std::collections::VecDeque;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

use anyhow::{bail, ensure};

use crate::mp3_tables::{LINBITS, QUAD_A_CODES, QUAD_A_LENS, SYNTHESIS_D, pair_table};

pub const RATES: [u32; 3] = [44_100, 48_000, 32_000];
const BITRATES: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const SFB_LONG: [[usize; 23]; 3] = [
	[0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576],
	[0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384, 576],
	[0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448, 550, 576],
];
const SFB_SHORT: [[usize; 14]; 3] = [
	[0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
	[0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
	[0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
];

const FRAME: usize = 2 * 576usize;
const MAX_VALUE: usize = 15 + (1 << 13) - 1;
const ALIAS_C: [f64; 8] = [-0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037];
const SLEN: [(u32, u32); 16] = [(0, 0), (0, 1), (0, 2), (0, 3), (3, 0), (1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3), (3, 1), (3, 2), (3, 3), (4, 2), (4, 3)];

const TAG_ENCODER: &[u8; 9] = b"LAMEfoldw";

const INFO_LEN: usize = 4 + 4 + 4 + 4 + 100 + 4;

pub(crate) fn bitrate_index(Kbps: u32) -> usize {
	(1..BITRATES.len()).min_by_key(|&I| BITRATES[I].abs_diff(Kbps)).unwrap_or(1)
}

struct Model {
	edges: Vec<usize>,
	spread: Vec<f64>,
	ath: Vec<f64>,
	bark: Vec<f64>,
}

impl Model {
	fn new(Edges: &[usize], Rate: u32) -> Self {

		let Lines = Edges[Edges.len() - 1] as f64;
		let Hz = |Line: f64| Line * f64::from(Rate) / 2.0 / Lines;
		let Bark = |F: f64| 13.0 * (0.00076 * F).atan() + 3.5 * (F / 7500.0).powi(2).atan();
		let N = Edges.len() - 1;
		let Centre: Vec<f64> = (0..N).map(|b| Bark(Hz((Edges[b] + Edges[b + 1]) as f64 / 2.0))).collect();
		let mut Spread = vec![0.0; N * N];
		for b in 0..N {
			for J in 0..N {
				let Dz = Centre[b] - Centre[J] + 0.474;
				let Db = 15.81 + 7.5 * Dz - 17.5 * (1.0 + Dz * Dz).sqrt();
				Spread[b * N + J] = if Db < -60.0 { 0.0 } else { 10f64.powf(Db / 10.0) };
			}
		}
		let Ath = (0..N).map(|b| (Edges[b]..Edges[b + 1]).map(|I| hearing(Hz(I as f64 + 0.5))).fold(f64::MAX, f64::min)).collect();
		Self { edges: Edges.to_vec(), spread: Spread, ath: Ath, bark: Centre }

	}

	fn masking(&self, Spectrum: &[f64], Out: &mut [f64]) {

		let N = self.edges.len() - 1;
		let mut Weighted = [0.0f64; 22];
		for (b, W) in Weighted.iter_mut().enumerate().take(N) {
			let Lines = &Spectrum[self.edges[b]..self.edges[b + 1]];
			let Energy: f64 = Lines.iter().map(|X| X * X).sum();
			if Energy <= 0.0 {
				continue;
			}
			let Mean = Energy / Lines.len() as f64;
			let LogMean = Lines.iter().map(|X| (X * X + Mean * 1e-6).ln()).sum::<f64>() / Lines.len() as f64;
			let FlatnessDb = 10.0 * (LogMean.exp() / Mean).log10();
			let Tonality = ((-FlatnessDb - 6.0) / 15.0).clamp(0.0, 1.0);
			let Low = 30.0 - 2.4 * (self.bark[b] - 4.0).max(0.0);
			*W = Energy * 10f64.powf(-(8.0 + 10.0 * Tonality).max(Low) / 10.0);
		}
		for (b, O) in Out.iter_mut().enumerate().take(N) {
			*O = self.spread[b * N..(b + 1) * N].iter().zip(&Weighted).map(|(S, W)| S * W).sum();
		}

	}
}

fn hearing(Hz: f64) -> f64 {

	let K = Hz.max(20.0) / 1000.0;
	let Db = 3.64 * K.powf(-0.8) - 6.5 * (-0.6 * (K - 3.3).powi(2)).exp() + 1e-3 * K.powi(4);
	10f64.powf((Db - 96.0f64) / 10.0) * 1.0f64

}

#[derive(Clone, Copy)]
struct Segment {
	start: usize,
	end: usize,
	sf: Option<usize>,
	window: usize,
	slen2: bool,
}

struct Tables {
	window: [f64; 512],
	matrix: [[f64; 64]; 32],
	long_cos: [[f64; 36]; 18],
	short_cos: [[f64; 12]; 6],
	windows: [[f64; 36]; 4],
	short_window: [f64; 12],
	alias_cs: [f64; 8],
	alias_ca: [f64; 8],
	pow43: Vec<f64>,
	long: Model,
	short: Model,
	long_segments: Vec<Segment>,
	short_segments: Vec<Segment>,
	short_order: Vec<usize>,
	sfb: &'static [usize; 23],
}

impl Tables {
	fn new(RateIndex: usize) -> Box<Self> {

		let Rate = RATES[RateIndex];
		let LongSine = |N: usize| (PI / 36.0 * (N as f64 + 0.5)).sin();
		let ShortSine = |N: usize| (PI / 12.0 * (N as f64 + 0.5)).sin();
		let mut Window = [0.0; 512];
		for (W, D) in Window.iter_mut().zip(SYNTHESIS_D) {
			*W = D / 32.0;
		}
		let mut Matrix = [[0.0; 64]; 32];
		for (K, Row) in Matrix.iter_mut().enumerate() {
			for (I, M) in Row.iter_mut().enumerate() {
				*M = ((2 * K + 1) as f64 * (I as f64 - 16.0) * PI / 64.0).cos();
			}
		}
		let mut LongCos = [[0.0; 36]; 18];
		for (K, Row) in LongCos.iter_mut().enumerate() {
			for (N, C) in Row.iter_mut().enumerate() {
				*C = (PI / 72.0 * (2 * N + 19) as f64 * (2 * K + 1) as f64).cos() / 9.0;
			}
		}
		let mut ShortCos = [[0.0; 12]; 6];
		for (K, Row) in ShortCos.iter_mut().enumerate() {
			for (N, C) in Row.iter_mut().enumerate() {
				*C = (PI / 24.0 * (2 * N + 7) as f64 * (2 * K + 1) as f64).cos() / 3.0;
			}
		}
		let mut Windows = [[0.0; 36]; 4];
		for N in 0..36 {
			Windows[0u8 as usize][N] = LongSine(N);
			Windows[1u8 as usize][N] = match N {
				0..18 => LongSine(N),
				18..24 => 1.0,
				24..30 => ShortSine(N - 18),
				_ => 0.0,
			};
			Windows[3u8 as usize][N] = match N {
				0..6 => 0.0,
				6..12 => ShortSine(N - 6),
				12..18 => 1.0,
				_ => LongSine(N),
			};
		}
		let ShortWindow = std::array::from_fn(ShortSine);
		let (mut AliasCs, mut AliasCa) = ([0.0; 8], [0.0; 8]);
		for (I, C) in ALIAS_C.iter().enumerate() {
			let D = (1.0 + C * C).sqrt();
			AliasCs[I] = 1.0 / D;
			AliasCa[I] = C / D;
		}
		let Sfb = &SFB_LONG[RateIndex];
		let Sfs = &SFB_SHORT[RateIndex];
		let LongSegments = (0..22).map(|b| Segment { start: Sfb[b], end: Sfb[b + 1], sf: (b < 21).then_some(b), window: 0, slen2: b >= 11 }).collect();
		let (mut ShortSegments, mut ShortOrder) = (Vec::new(), Vec::new());
		for b in 0..13 {
			let Width = Sfs[b + 1] - Sfs[b];
			for W in 0..3 {
				let Start = 3 * Sfs[b] + W * Width;
				ShortSegments.push(Segment { start: Start, end: Start + Width, sf: (b < 12).then_some(b * 3 + W), window: W, slen2: b >= 6 });
				ShortOrder.extend((Sfs[b]..Sfs[b + 1]).map(|J| 3 * J + W));
			}
		}
		Box::new(Tables {
			window: Window,
			matrix: Matrix,
			long_cos: LongCos,
			short_cos: ShortCos,
			windows: Windows,
			short_window: ShortWindow,
			alias_cs: AliasCs,
			alias_ca: AliasCa,
			pow43: (0..=MAX_VALUE).map(|I| (I as f64).powf(4.0 / 3.0)).collect(),
			long: Model::new(Sfb, Rate),
			short: Model::new(Sfs, Rate),
			long_segments: LongSegments,
			short_segments: ShortSegments,
			short_order: ShortOrder,
			sfb: Sfb,
		})

	}
}

struct Channel {
	fifo: [f64; 512],
	previous: [[f64; 18]; 32],
	thirds: [f64; 3],
	last_masking: [f64; 22],
}

impl Channel {
	fn attack(&mut self, Subbands: &[[f64; 18]; 32]) -> bool {

		let mut E = [0.0; 6];
		E[..3].copy_from_slice(&self.thirds);
		for (J, Third) in E[3..].iter_mut().enumerate() {
			*Third = Subbands[1..].iter().map(|S| S[6 * J..6 * J + 6].iter().map(|V| V * V).sum::<f64>()).sum();
		}
		self.thirds.copy_from_slice(&E[3..]);
		(3..6).any(|J| E[J] > 2e-5f64 && E[J] > 10.0f64 * E[J - 3..J].iter().copied().fold(0.0, f64::max))

	}
}

struct Block {
	subbands: Vec<[[f64; 18]; 32]>,
	attack: bool,
}

struct Unit {
	block: u8,
	x: [f64; 576usize],
	xmin: [f64; 39],
}

#[derive(Clone, Copy)]
struct Steps {
	sf: [u8; 39],
	sbg: [u8; 3],
	scale: bool,
	compress: u32,
	part2: u32,
	silent: [bool; 39],
}

const NO_STEPS: Steps = Steps { sf: [0; 39], sbg: [0; 3], scale: false, compress: 0, part2: 0, silent: [false; 39] };

struct Coded {
	block: u8,
	gain: u32,
	steps: Steps,
	ix: [u32; 576usize],
	plan: Plan,
}

pub struct Mp3Encoder {
	channels: usize,
	rate_index: usize,
	bitrate_index: usize,
	t: Box<Tables>,
	state: Vec<Channel>,
	pending: Vec<Vec<f32>>,
	taken: u64,
	samples: u64,
	info_len: usize,
	music_crc: u16,
	ahead: VecDeque<Block>,
	last_type: u8,
	padding_rest: u64,
	resv: usize,
	resv_max: usize,
	out: Output,
	frames: u32,
}

impl Mp3Encoder {
	pub fn new(Rate: u32, Channels: usize, Kbps: u32) -> anyhow::Result<Self> {

		let Some(RateIndex) = RATES.iter().position(|&R| R == Rate) else {
			bail!("MP3 takes 32, 44.1 or 48 kHz, not {Rate} Hz");
		};
		ensure!(matches!(Channels, 1 | 2), "MP3 takes mono or stereo sound, not {Channels} channels: FLAC or WAV keeps them");
		let bitrate_index = bitrate_index(Kbps);
		let FrameBits = 144_000 * BITRATES[bitrate_index] as usize / Rate as usize * 8;
		let Buffer: usize = if BITRATES[bitrate_index] == 320 { 8 * 1440 } else { 7680 };
		let mut E = Self {
			channels: Channels,
			rate_index: RateIndex,
			bitrate_index,
			t: Tables::new(RateIndex),
			state: (0..Channels).map(|_| Channel { fifo: [0.0; 512], previous: [[0.0; 18]; 32], thirds: [0.0; 3], last_masking: [f64::MAX; 22] }).collect(),
			pending: vec![Vec::new(); Channels],
			taken: 0,
			samples: 0,
			info_len: 0,
			music_crc: 0,
			ahead: VecDeque::new(),
			last_type: 0u8,
			padding_rest: 0,
			resv: 0,
			resv_max: Buffer.saturating_sub(FrameBits).min(4088) / 8,
			out: Output { bytes: Vec::new(), base: 0, parts: VecDeque::new() },
			frames: 0,
		};
		E.out.bytes = E.info_frame();
		E.info_len = E.out.bytes.len();
		Ok(E)

	}

	#[cfg(test)]
	pub(crate) fn kbps(&self) -> u32 {
		BITRATES[self.bitrate_index]
	}

	pub fn encode(&mut self, Planar: &[&[f32]]) -> Vec<u8> {

		for (Pending, Samples) in self.pending.iter_mut().zip(Planar) {
			Pending.extend_from_slice(Samples);
		}
		self.taken += Planar.first().map_or(0, |S| S.len()) as u64;
		let mut At = 0;
		while self.pending[0].len() - At >= 576usize {
			self.analyse(At);
			At += 576usize;
		}
		for Pending in &mut self.pending {
			Pending.drain(..At);
		}
		while self.ahead.len() >= 3 {
			self.frame();
		}
		self.give(self.resv)

	}

	fn give(&mut self, Keep: usize) -> Vec<u8> {

		let From = self.out.base;
		let Bytes = self.out.release(Keep);
		let Info = self.info_len.saturating_sub(From).min(Bytes.len());
		self.music_crc = crc16(self.music_crc, &Bytes[Info..]);
		Bytes

	}

	pub fn finish(&mut self) -> Vec<u8> {

		self.samples = self.taken;
		let Total = self.taken.div_ceil(FRAME as u64) * FRAME as u64 + (FRAME + 576usize) as u64;
		let Silence = vec![0.0f32; (Total - self.taken) as usize];
		let Refs: Vec<&[f32]> = (0..self.channels).map(|_| Silence.as_slice()).collect();
		let mut Out = self.encode(&Refs);
		Out.extend(self.give(0));
		Out

	}

	pub fn info(&self) -> Vec<u8> {

		let mut File = self.info_frame();
		let At = 4 + self.side_len();
		let Len = u32::try_from(self.out.base).unwrap_or(u32::MAX);
		File[At + 8..At + 12].copy_from_slice(&self.frames.to_be_bytes());
		File[At + 12..At + 16].copy_from_slice(&Len.to_be_bytes());
		let Lame = At + INFO_LEN;
		let Padding = (u64::from(self.frames) * FRAME as u64).saturating_sub(528u64 + self.samples).min(4095);
		let Trim = ((528u64 as u32) << 12) | Padding as u32;
		File[Lame + 21..Lame + 24].copy_from_slice(&Trim.to_be_bytes()[1..]);
		File[Lame + 28..Lame + 32].copy_from_slice(&Len.to_be_bytes());
		File[Lame + 32..Lame + 34].copy_from_slice(&self.music_crc.to_be_bytes());
		let Tag = crc16(0, &File[..Lame + 34]);
		File[Lame + 34..Lame + 36].copy_from_slice(&Tag.to_be_bytes());
		File

	}

	fn side_len(&self) -> usize {
		if self.channels == 1 { 17 } else { 32 }
	}

	fn info_frame(&self) -> Vec<u8> {

		let At = 4 + self.side_len();
		let LenAt = |b: usize| 144_000 * BITRATES[b] as usize / RATES[self.rate_index] as usize;
		let Bitrate = (self.bitrate_index..BITRATES.len()).find(|&b| LenAt(b) >= At + INFO_LEN + 36usize).unwrap_or(BITRATES.len() - 1);
		let mut W = BitWriter::default();
		self.header(&mut W, Bitrate, false, false);
		let mut Frame = W.into_bytes();
		Frame.resize(At, 0);
		Frame.extend_from_slice(b"Info");
		Frame.extend_from_slice(&0x0Fu32.to_be_bytes());
		Frame.resize(At + 16, 0);
		Frame.extend((0..100).map(|I| (I * 256 / 100) as u8));
		Frame.resize(At + INFO_LEN, 0);
		Frame.extend_from_slice(TAG_ENCODER);
		Frame.resize(LenAt(Bitrate), 0);
		Frame

	}

	fn header(&self, W: &mut BitWriter, Bitrate: usize, Padding: bool, MidSide: bool) {

		W.put(0xFFFB, 16);
		W.put(Bitrate as u32, 4);
		W.put(self.rate_index as u32, 2);
		W.put(u32::from(Padding), 1);
		W.put(0, 1);
		W.put(if self.channels == 1 { 3 } else { 1 }, 2);
		W.put(if MidSide { 2 } else { 0 }, 2);
		W.put(0, 1);
		W.put(1, 1);
		W.put(0, 2);

	}

	fn next_size(&mut self) -> (usize, bool) {

		let Rate = u64::from(RATES[self.rate_index]);
		let PerFrame = 144_000 * u64::from(BITRATES[self.bitrate_index]);
		let mut Bytes = (PerFrame / Rate) as usize;
		self.padding_rest += PerFrame % Rate;
		let Padding = self.padding_rest >= Rate;
		if Padding {
			self.padding_rest -= Rate;
			Bytes += 1;
		}
		(Bytes, Padding)

	}

	fn analyse(&mut self, At: usize) {

		let mut Subbands = Vec::with_capacity(self.channels);
		let mut Attack = false;
		for Ch in 0..self.channels {
			let mut Samples = [0.0f32; 576usize];
			Samples.copy_from_slice(&self.pending[Ch][At..At + 576usize]);
			let S = self.filterbank(Ch, &Samples);
			Attack |= self.state[Ch].attack(&S);
			Subbands.push(S);
		}
		self.ahead.push_back(Block { subbands: Subbands, attack: Attack });

	}

	fn filterbank(&mut self, Ch: usize, Samples: &[f32; 576usize]) -> [[f64; 18]; 32] {

		let T = &*self.t;
		let State = &mut self.state[Ch];
		let mut Subbands = [[0.0f64; 18]; 32];
		for (Time, Block) in Samples.as_chunks::<32>().0.iter().enumerate() {
			State.fifo.copy_within(0..480, 32);
			for (I, S) in Block.iter().enumerate() {
				State.fifo[31 - I] = f64::from(*S);
			}
			let mut Y = [0.0f64; 64];
			for (I, Yi) in Y.iter_mut().enumerate() {
				*Yi = (0..8).map(|J| T.window[I + 64 * J] * State.fifo[I + 64 * J]).sum();
			}
			for (K, Row) in T.matrix.iter().enumerate() {
				let S: f64 = Row.iter().zip(&Y).map(|(M, V)| M * V).sum();
				Subbands[K][Time] = if K % 2 == 1 && Time % 2 == 1 { -S } else { S };
			}
		}
		Subbands

	}

	fn spectrum(&mut self, Ch: usize, Subbands: &[[f64; 18]; 32], Block: u8) -> [f64; 576usize] {

		let T = &*self.t;
		let State = &mut self.state[Ch];
		let mut Xr = [0.0f64; 576usize];
		for (Sb, Out) in Xr.as_chunks_mut::<18>().0.iter_mut().enumerate() {
			let mut Z = [0.0f64; 36];
			Z[..18].copy_from_slice(&State.previous[Sb]);
			Z[18..].copy_from_slice(&Subbands[Sb]);
			if Block == 2u8 {
				for W in 0..3 {
					let mut V = [0.0f64; 12];
					for (N, Vn) in V.iter_mut().enumerate() {
						*Vn = T.short_window[N] * Z[6 + 6 * W + N];
					}
					for (K, Row) in T.short_cos.iter().enumerate() {
						Out[3 * K + W] = Row.iter().zip(&V).map(|(C, V)| C * V).sum();
					}
				}
			} else {
				let Win = &T.windows[Block as usize];
				for (N, Zn) in Z.iter_mut().enumerate() {
					*Zn *= Win[N];
				}
				for (K, Row) in T.long_cos.iter().enumerate() {
					Out[K] = Row.iter().zip(&Z).map(|(C, V)| C * V).sum();
				}
			}
		}
		State.previous = *Subbands;
		if Block != 2u8 {
			for Sb in 0..31 {
				for I in 0..8 {
					let (Up, Down) = (Sb * 18 + 17 - I, (Sb + 1) * 18 + I);
					let (Bu, Bd) = (Xr[Up], Xr[Down]);
					Xr[Up] = Bu * T.alias_cs[I] + Bd * T.alias_ca[I];
					Xr[Down] = Bd * T.alias_cs[I] - Bu * T.alias_ca[I];
				}
			}
		}
		Xr

	}

	fn unit(&mut self, Ch: usize, Lines: &[f64; 576usize], Block: u8) -> Unit {

		let T = &*self.t;
		let State = &mut self.state[Ch];
		let mut U = Unit { block: Block, x: [0.0; 576usize], xmin: [0.0; 39] };
		let mut Masking = [0.0f64; 22];
		if Block == 2u8 {
			for (X, &N) in U.x.iter_mut().zip(&T.short_order) {
				*X = Lines[N];
			}
			let mut Window = [0.0f64; 192];
			for W in 0..3 {
				for (J, V) in Window.iter_mut().enumerate() {
					*V = Lines[3 * J + W];
				}
				T.short.masking(&Window, &mut Masking);
				for b in 0..13 {
					U.xmin[b * 3 + W] = Masking[b].max(T.short.ath[b]);
				}
			}
			State.last_masking = [f64::MAX; 22];
		} else {
			U.x = *Lines;
			T.long.masking(Lines, &mut Masking);
			for b in 0..22 {
				U.xmin[b] = Masking[b].min(2.0 * State.last_masking[b]).max(T.long.ath[b]);
				State.last_masking[b] = Masking[b];
			}
		}
		U

	}

	fn frame(&mut self) {

		let First = self.ahead.pop_front().expect("three granules ahead");
		let Second = self.ahead.pop_front().expect("three granules ahead");
		let Next = self.ahead.front().is_some_and(|b| b.attack);
		let Kind0 = block_type(self.last_type, First.attack, Second.attack);
		let Kinds = [Kind0, block_type(Kind0, Second.attack, Next)];
		self.last_type = Kinds[1];
		let mut Units = Vec::with_capacity(2 * self.channels);
		for (Block, Kind) in [(&First, Kinds[0]), (&Second, Kinds[1])] {
			for (Ch, Subbands) in Block.subbands.iter().enumerate() {
				let Lines = self.spectrum(Ch, Subbands, Kind);
				Units.push(self.unit(Ch, &Lines, Kind));
			}
		}
		let mid_side = self.channels == 2 && mid_side(&self.t, &mut Units);
		let (Bytes, Padding) = self.next_size();
		let Part = Bytes - 4 - self.side_len();
		let T = &*self.t;
		let Fits: Vec<Fit> = Units.iter().map(|U| Fit::new(T, U)).collect();
		let Prepared: Vec<(i32, Steps, usize)> = Fits.iter().zip(&Units).map(|(F, U)| F.prepare(&U.xmin)).collect();

		let (Mean, Resv, ResvMax) = (Part * 8, self.resv * 8, self.resv_max * 8);
		let Avail = Resv + Mean;
		let Spend = Avail.saturating_sub(ResvMax);
		let Most = (Mean + Resv.min(ResvMax * 6 / 10)).max(Spend).min(Avail);
		let Total: usize = Prepared.iter().map(|P| P.2.min(4095usize)).sum();
		let mut Unused = 0;
		let Coded: Vec<Coded> = Fits
			.iter()
			.zip(&Prepared)
			.zip(&Units)
			.map(|((Fit, &(Gain, Steps, Demand)), U)| {
				let D = Demand.min(4095usize);
				let Allot = if Total > Most {
					D * Most / Total
				} else if Total < Spend {
					(D + (Spend - Total) / Prepared.len() + Unused).min(4095usize)
				} else {
					D
				};
				let C = Fit.settle(U.block, Gain, Steps, Demand, Allot);
				Unused = Allot.saturating_sub((C.plan.bits + C.steps.part2) as usize);
				C
			})
			.collect();

		let mut Head = BitWriter::default();
		self.header(&mut Head, self.bitrate_index, Padding, mid_side);
		Head.put(self.resv as u32, 9);
		Head.put(0, if self.channels == 1 { 5 } else { 3 });
		Head.put(0, 4 * self.channels as u32);
		let mut Main = BitWriter::default();
		for (C, U) in Coded.iter().zip(&Units) {
			side_info(&mut Head, C);
			scalefactors(&mut Main, C);
			write(&C.ix, &U.x, &C.plan, &mut Main);
		}
		debug_assert_eq!(Main.len, Coded.iter().map(|C| u64::from(C.plan.bits + C.steps.part2)).sum::<u64>());
		let Used = Main.len.div_ceil(8) as usize;
		debug_assert!(Used <= self.resv + Part, "a frame's data overran it");
		self.out.place(&Head.into_bytes(), Part, self.resv, &Main.into_bytes());
		self.resv = (self.resv + Part - Used).min(self.resv_max);
		self.frames += 1;

	}
}

fn block_type(Before: u8, Now: bool, Next: bool) -> u8 {
	if Now || (Before == 2u8 && Next) {
		2u8
	} else if Next {
		1u8
	} else if Before == 2u8 {
		3u8
	} else {
		0u8
	}
}

fn mid_side(T: &Tables, Units: &mut [Unit]) -> bool {

	let (mut Lr, mut Ms) = (0.0, 0.0);
	let mut Converted = Vec::with_capacity(Units.len());
	for Pair in Units.chunks(2) {
		let (L, R) = (&Pair[0], &Pair[1]);
		let Segments = if L.block == 2u8 { &T.short_segments } else { &T.long_segments };
		let mut M = Unit { block: L.block, x: [0.0; 576usize], xmin: [0.0; 39] };
		let mut S = Unit { block: L.block, x: [0.0; 576usize], xmin: [0.0; 39] };
		for I in 0..576usize {
			M.x[I] = (L.x[I] + R.x[I]) * FRAC_1_SQRT_2;
			S.x[I] = (L.x[I] - R.x[I]) * FRAC_1_SQRT_2;
		}
		for I in 0..Segments.len() {
			M.xmin[I] = L.xmin[I].min(R.xmin[I]);
			S.xmin[I] = M.xmin[I];
		}
		Lr += entropy(L, Segments) + entropy(R, Segments);
		Ms += entropy(&M, Segments) + entropy(&S, Segments);
		Converted.push(M);
		Converted.push(S);
	}
	if Ms < Lr {
		for (U, C) in Units.iter_mut().zip(Converted) {
			*U = C;
		}
	}
	Ms < Lr

}

fn entropy(U: &Unit, Segments: &[Segment]) -> f64 {
	Segments
		.iter()
		.zip(&U.xmin)
		.map(|(Seg, &Xmin)| {
			let Energy: f64 = U.x[Seg.start..Seg.end].iter().map(|X| X * X).sum();
			if Energy > Xmin { (Seg.end - Seg.start) as f64 * (Energy / Xmin).log2() } else { 0.0 }
		})
		.sum()
}

struct Fit<'a> {
	t: &'a Tables,
	segments: &'a [Segment],
	regions: Regions,
	short: bool,
	xa: [f64; 576usize],
	x34: [f64; 576usize],
}

impl<'a> Fit<'a> {
	fn new(T: &'a Tables, U: &Unit) -> Self {

		let mut Xa = [0.0; 576usize];
		let mut X34 = [0.0; 576usize];
		for ((A, A34), X) in Xa.iter_mut().zip(X34.iter_mut()).zip(&U.x) {
			*A = X.abs();
			*A34 = (*A * A.sqrt()).sqrt();
		}
		let Short = U.block == 2u8;
		Fit {
			t: T,
			segments: if Short { &T.short_segments } else { &T.long_segments },
			regions: if U.block == 0u8 { Regions::Bands(T.sfb) } else { Regions::Switched },
			short: Short,
			xa: Xa,
			x34: X34,
		}

	}

	fn eff(&self, Seg: &Segment, Gain: i32, S: &Steps) -> i32 {

		let mut G = Gain - 8 * i32::from(S.sbg[Seg.window]);
		if let Some(K) = Seg.sf {
			G -= i32::from(S.sf[K]) * if S.scale { 4 } else { 2 };
		}
		G

	}

	fn noise(&self, Seg: &Segment, Eff: i32) -> f64 {

		let Q = (-0.1875 * f64::from(Eff - 210)).exp2();
		let R = (0.25 * f64::from(Eff - 210)).exp2();
		let mut noise = 0.0;
		for I in Seg.start..Seg.end {
			let V = self.x34[I] * Q + 0.4054;
			if V >= (MAX_VALUE + 1) as f64 {
				return f64::INFINITY;
			}
			let D = self.xa[I] - self.t.pow43[V as usize] * R;
			noise += D * D;
		}
		noise

	}

	fn target(&self, Seg: &Segment, Xmin: f64) -> Option<i32> {

		let Lines = Seg.start..Seg.end;
		let Energy: f64 = self.xa[Lines.clone()].iter().map(|X| X * X).sum();
		if Energy <= Xmin {
			return None;
		}
		let Top = self.x34[Lines].iter().copied().fold(0.0, f64::max);
		let mut Lo = ((210.0 - (MAX_VALUE as f64 / Top).log2() / 0.1875).floor() as i32 + 1).clamp(-1000, 255);
		let mut Hi = 255;
		while Lo < Hi {
			let Mid = (Lo + Hi + 1).div_euclid(2);
			if self.noise(Seg, Mid) <= Xmin {
				Lo = Mid;
			} else {
				Hi = Mid - 1;
			}
		}
		Some(Lo)

	}

	fn steps(&self, mut Gain: i32, Targets: &[Option<i32>]) -> (i32, Steps) {

		let mut S = NO_STEPS;
		for _ in 0..4 {
			S = NO_STEPS;
			if self.short {
				for (W, Sbg) in S.sbg.iter_mut().enumerate() {
					let Shared = self
						.segments
						.iter()
						.zip(Targets)
						.filter(|(Seg, _)| Seg.sf.is_some() && Seg.window == W)
						.filter_map(|(_, T)| T.map(|T| Gain - T))
						.min();
					*Sbg = Shared.map_or(0, |M| (M / 8).clamp(0, 7)) as u8;
				}
			}
			let mut Deficit = 0;
			for Scale in [false, true] {
				let Mult = if Scale { 4 } else { 2 };
				S.scale = Scale;
				Deficit = 0;
				for (Seg, T) in self.segments.iter().zip(Targets) {
					let (Some(K), Some(T)) = (Seg.sf, *T) else { continue };
					let Need = (Gain - 8 * i32::from(S.sbg[Seg.window]) - T).max(0);
					let Limit = if Seg.slen2 { 7 } else { 15 };
					S.sf[K] = ((Need + Mult - 1) / Mult).min(Limit) as u8;
					Deficit = Deficit.max(Need - Limit * Mult);
				}
				if Deficit <= 0 {
					break;
				}
			}
			if Deficit <= 0 || Gain == 0 {
				break;
			}
			Gain = (Gain - Deficit).max(0);
		}
		let Width = |V: u8| 8 - V.leading_zeros();
		let (mut W1, mut W2) = (0, 0);
		for Seg in self.segments {
			if let Some(K) = Seg.sf {
				if Seg.slen2 {
					W2 = W2.max(Width(S.sf[K]));
				} else {
					W1 = W1.max(Width(S.sf[K]));
				}
			}
		}
		let (N1, N2) = if self.short { (18, 18) } else { (11, 10) };
		let (Compress, Part2) = SLEN
			.iter()
			.enumerate()
			.filter(|&(_, &(A, b))| A >= W1 && b >= W2)
			.map(|(K, &(A, b))| (K as u32, N1 * A + N2 * b))
			.min_by_key(|&(_, Bits)| Bits)
			.unwrap_or((15, N1 * 4 + N2 * 3));
		S.compress = Compress;
		S.part2 = Part2;
		(Gain, S)

	}

	fn values(&self, Gain: i32, S: &Steps, Ix: &mut [u32; 576usize]) -> bool {

		for (N, Seg) in self.segments.iter().enumerate() {
			if S.silent[N] {
				Ix[Seg.start..Seg.end].fill(0);
				continue;
			}
			let Q = (-0.1875 * f64::from(self.eff(Seg, Gain, S) - 210)).exp2();
			for I in Seg.start..Seg.end {
				let V = self.x34[I] * Q + 0.4054;
				if V >= (MAX_VALUE + 1) as f64 {
					return false;
				}
				Ix[I] = V as u32;
			}
		}
		true

	}

	fn cost(&self, Gain: i32, S: &Steps, Ix: &mut [u32; 576usize]) -> Option<(usize, Plan)> {
		self.values(Gain, S, Ix).then(|| {
			let P = plan(Ix, self.regions);
			((P.bits + S.part2) as usize, P)
		})
	}

	fn prepare(&self, Xmin: &[f64; 39]) -> (i32, Steps, usize) {

		let mut Targets = [None; 39];
		for ((T, Seg), &X) in Targets.iter_mut().zip(self.segments).zip(Xmin) {
			*T = self.target(Seg, X);
		}
		let Targets = &Targets[..self.segments.len()];
		let Coarsest = self.segments.iter().zip(Targets).filter(|(Seg, _)| Seg.sf.is_some()).filter_map(|(_, T)| *T).max();
		let Gain = Coarsest.or_else(|| Targets.iter().flatten().copied().max()).unwrap_or(255).clamp(0, 255);
		let (Gain, mut Steps) = self.steps(Gain, Targets);
		for (N, (Silent, Seg)) in Steps.silent.iter_mut().zip(self.segments).enumerate() {
			let Ath = if self.short { self.t.short.ath[N / 3] } else { self.t.long.ath[N] };
			*Silent = self.xa[Seg.start..Seg.end].iter().map(|X| X * X).sum::<f64>() <= Ath;
		}
		let Demand = self.cost(Gain, &Steps, &mut [0; 576usize]).map_or(usize::MAX, |(Bits, _)| Bits);
		(Gain, Steps, Demand)

	}

	fn settle(&self, Block: u8, Gain: i32, Steps: Steps, Demand: usize, Allot: usize) -> Coded {

		let mut Ix = [0u32; 576usize];
		let Fits = |G: i32, Ix: &mut [u32; 576usize]| self.cost(G, &Steps, Ix).is_some_and(|(Bits, _)| Bits <= Allot);
		let (mut Lo, mut Hi) = match Demand.cmp(&Allot) {
			std::cmp::Ordering::Less => (0, Gain),
			std::cmp::Ordering::Equal => (Gain, Gain),
			std::cmp::Ordering::Greater => (Gain + 1, 255),
		};
		if Demand > Allot && !Fits(255, &mut Ix) {
			if self.cost(255, &NO_STEPS, &mut Ix).is_some_and(|(Bits, _)| Bits <= Allot) {
				let P = plan(&Ix, self.regions);
				return Coded { block: Block, gain: 255, steps: NO_STEPS, ix: Ix, plan: P };
			}
			let Zeros = [0u32; 576usize];
			return Coded { block: Block, gain: 0, steps: NO_STEPS, ix: Zeros, plan: plan(&Zeros, self.regions) };
		}
		while Lo < Hi {
			let Mid = (Lo + Hi).div_euclid(2);
			if Fits(Mid, &mut Ix) {
				Hi = Mid;
			} else {
				Lo = Mid + 1;
			}
		}
		let (_, P) = self.cost(Lo, &Steps, &mut Ix).expect("the gain found fits");
		Coded { block: Block, gain: Lo as u32, steps: Steps, ix: Ix, plan: P }

	}
}

fn crc16(Crc: u16, Data: &[u8]) -> u16 {

	const TABLE: [u16; 256] = {
		let mut T = [0u16; 256];
		let mut I = 0;
		while I < 256 {
			let mut C = I as u16;
			let mut K = 0;
			while K < 8 {
				C = if C & 1 != 0 { (C >> 1) ^ 0xA001 } else { C >> 1 };
				K += 1;
			}
			T[I] = C;
			I += 1;
		}
		T
	};
	Data.iter().fold(Crc, |Crc, &b| (Crc >> 8) ^ TABLE[usize::from((Crc ^ u16::from(b)) as u8)])

}

fn side_info(W: &mut BitWriter, C: &Coded) {

	W.put(C.plan.bits + C.steps.part2, 12);
	W.put(C.plan.big_values, 9);
	W.put(C.gain, 8);
	W.put(C.steps.compress, 4);
	if C.block == 0u8 {
		W.put(0, 1);
		for T in C.plan.tables {
			W.put(T, 5);
		}
		W.put(C.plan.region0_count, 4);
		W.put(C.plan.region1_count, 3);
	} else {
		W.put(1, 1);
		W.put(u32::from(C.block), 2);
		W.put(0, 1);
		for T in &C.plan.tables[..2] {
			W.put(*T, 5);
		}
		for G in C.steps.sbg {
			W.put(u32::from(G), 3);
		}
	}
	W.put(0, 1);
	W.put(u32::from(C.steps.scale), 1);
	W.put(C.plan.count1_table, 1);

}

fn scalefactors(W: &mut BitWriter, C: &Coded) {

	let (Slen1, Slen2) = SLEN[C.steps.compress as usize];
	let (First, All) = if C.block == 2u8 { (18, 36) } else { (11, 21) };
	for (K, &Sf) in C.steps.sf[..All].iter().enumerate() {
		W.put(u32::from(Sf), if K < First { Slen1 } else { Slen2 });
	}

}

#[derive(Default)]
struct BitWriter {
	bytes: Vec<u8>,
	acc: u64,
	held: u32,
	len: u64,
}

impl BitWriter {
	fn put(&mut self, Value: u32, Bits: u32) {

		if Bits == 0 {
			return;
		}
		self.acc = (self.acc << Bits) | u64::from(Value & (u32::MAX >> (32 - Bits)));
		self.held += Bits;
		self.len += u64::from(Bits);
		while self.held >= 8 {
			self.held -= 8;
			self.bytes.push((self.acc >> self.held) as u8);
		}

	}

	fn into_bytes(mut self) -> Vec<u8> {

		if self.held > 0 {
			self.bytes.push((self.acc << (8 - self.held)) as u8);
		}
		self.bytes

	}
}

struct Output {
	bytes: Vec<u8>,
	base: usize,
	parts: VecDeque<(usize, usize, usize)>,
}

impl Output {
	fn place(&mut self, Head: &[u8], Part: usize, Back: usize, Data: &[u8]) {

		let Frame = self.base + self.bytes.len();
		self.bytes.extend_from_slice(Head);
		let Start = self.base + self.bytes.len();
		self.bytes.resize(self.bytes.len() + Part, 0);
		let mut Spans = Vec::new();
		let mut Need = Back;
		for &(_, S, E) in self.parts.iter().rev() {
			if Need == 0 {
				break;
			}
			let Take = Need.min(E - S);
			Spans.push((E - Take, E));
			Need -= Take;
		}
		debug_assert_eq!(Need, 0, "the reservoir lends only what the frames before left");
		Spans.reverse();
		Spans.push((Start, Start + Part));
		let mut Data = Data.iter();
		'fill: for (S, E) in Spans {
			for P in S..E {
				let Some(&b) = Data.next() else { break 'fill };
				self.bytes[P - self.base] = b;
			}
		}
		debug_assert!(Data.next().is_none(), "a frame's data overran it");
		self.parts.push_back((Frame, Start, Start + Part));

	}

	fn release(&mut self, Keep: usize) -> Vec<u8> {

		let mut Cut = self.base + self.bytes.len();
		let (mut Kept, mut Need) = (0, Keep);
		for &(Frame, S, E) in self.parts.iter().rev() {
			if Need == 0 {
				break;
			}
			Cut = Frame;
			Kept += 1;
			Need = Need.saturating_sub(E - S);
		}
		let Gone = self.parts.len() - Kept;
		self.parts.drain(..Gone);
		let Out = self.bytes.drain(..Cut - self.base).collect();
		self.base = Cut;
		Out

	}
}

#[derive(Clone, Copy)]
enum Regions {
	Bands(&'static [usize; 23]),
	Switched,
}

struct Plan {
	big_values: u32,
	big_end: usize,
	count1_end: usize,
	region0_count: u32,
	region1_count: u32,
	region1: usize,
	region2: usize,
	tables: [u32; 3],
	count1_table: u32,
	bits: u32,
}

fn plan(Ix: &[u32; 576usize], Regions: Regions) -> Plan {

	let mut I = 576usize;
	while I >= 2 && Ix[I - 1] == 0 && Ix[I - 2] == 0 {
		I -= 2;
	}
	let Count1End = I;
	while I >= 4 && Ix[I - 4..I].iter().all(|&V| V <= 1) {
		I -= 4;
	}
	let BigEnd = I;
	let (Region0Count, Region1Count, Region1, Region2) = match Regions {
		Regions::Bands(Sfb) => {
			let BandAtOrBelow = |Pos: usize| Sfb.iter().rposition(|&b| b <= Pos).unwrap_or(0);
			let Region0Count = BandAtOrBelow(BigEnd / 3).saturating_sub(1).min(15);
			let Region1Count = BandAtOrBelow(BigEnd * 2 / 3).saturating_sub(Region0Count + 2).min(7);
			let Region1 = Sfb[(Region0Count + 1).min(22)].min(BigEnd);
			let Region2 = Sfb[(Region0Count + Region1Count + 2).min(22)].min(BigEnd);
			(Region0Count as u32, Region1Count as u32, Region1, Region2)
		}
		Regions::Switched => (0, 0, 36.min(BigEnd), BigEnd),
	};
	let mut Tables = [0u32; 3];
	let mut Bits = 0u32;
	for (R, (A, b)) in [(0, Region1), (Region1, Region2), (Region2, BigEnd)].into_iter().enumerate() {
		let (Table, N) = best_table(&Ix[A..b]);
		Tables[R] = Table;
		Bits += N;
	}
	let (mut ABits, mut BBits) = (0u32, 0u32);
	for Q in Ix[BigEnd..Count1End].as_chunks::<4>().0 {
		let Signs = Q.iter().filter(|&&V| V != 0).count() as u32;
		ABits += u32::from(QUAD_A_LENS[quad_index(Q)]) + Signs;
		BBits += 4 + Signs;
	}
	let Count1Table = u32::from(BBits < ABits);
	Bits += ABits.min(BBits);
	Plan { big_values: (BigEnd / 2) as u32, big_end: BigEnd, count1_end: Count1End, region0_count: Region0Count, region1_count: Region1Count, region1: Region1, region2: Region2, tables: Tables, count1_table: Count1Table, bits: Bits }

}

fn quad_index(Q: &[u32]) -> usize {
	(Q[0] * 8 + Q[1] * 4 + Q[2] * 2 + Q[3]) as usize
}

fn best_table(Values: &[u32]) -> (u32, u32) {

	let Max = Values.iter().copied().max().unwrap_or(0);
	let Wide: [u32; 2];
	let Candidates: &[u32] = match Max {
		0 => return (0, 0),
		1 => &[1],
		2 => &[2, 3],
		3 => &[5, 6],
		4..=5 => &[7, 8, 9],
		6..=7 => &[10, 11, 12],
		8..=15 => &[13, 15],
		_ => {
			let Pick = |mut Family: std::ops::Range<u32>| Family.find(|&T| Max - 15 < (1 << LINBITS[T as usize])).unwrap_or(Family.end - 1);
			Wide = [Pick(16..24), Pick(24..32)];
			&Wide
		}
	};
	Candidates.iter().map(|&T| (T, pair_bits(Values, T))).min_by_key(|&(_, N)| N).unwrap_or((0, 0))

}

fn pair_bits(Values: &[u32], Table: u32) -> u32 {

	let Some(P) = pair_table(Table as usize) else { return u32::MAX };
	let Linbits = LINBITS[Table as usize];
	let mut Bits = 0u32;
	for Pair in Values.chunks(2) {
		let (X, Y) = (Pair[0], Pair.get(1).copied().unwrap_or(0));
		Bits += u32::from(P.lens[X.min(15) as usize * P.xlen + Y.min(15) as usize]);
		for V in [X, Y] {
			if Linbits > 0 && V >= 15 {
				Bits += Linbits;
			}
			if V != 0 {
				Bits += 1;
			}
		}
	}
	Bits

}

fn write(Ix: &[u32; 576usize], Xr: &[f64; 576usize], Plan: &Plan, W: &mut BitWriter) {

	let Sign = |I: usize| u32::from(Xr[I] < 0.0);
	let Regions = [(0, Plan.region1), (Plan.region1, Plan.region2), (Plan.region2, Plan.big_end)];
	for (R, (A, b)) in Regions.into_iter().enumerate() {
		let Table = Plan.tables[R];
		let Some(P) = pair_table(Table as usize) else { continue };
		let Linbits = LINBITS[Table as usize];
		for I in (A..b).step_by(2) {
			let (X, Y) = (Ix[I], Ix[I + 1]);
			let At = X.min(15) as usize * P.xlen + Y.min(15) as usize;
			W.put(P.codes[At], u32::from(P.lens[At]));
			for (V, Pos) in [(X, I), (Y, I + 1)] {
				if Linbits > 0 && V >= 15 {
					W.put(V - 15, Linbits);
				}
				if V != 0 {
					W.put(Sign(Pos), 1);
				}
			}
		}
	}
	for (N, Q) in Ix[Plan.big_end..Plan.count1_end].as_chunks::<4>().0.iter().enumerate() {
		let At = quad_index(Q);
		if Plan.count1_table == 1 {
			W.put(15 - At as u32, 4);
		} else {
			W.put(QUAD_A_CODES[At], u32::from(QUAD_A_LENS[At]));
		}
		for (K, &V) in Q.iter().enumerate() {
			if V != 0 {
				W.put(Sign(Plan.big_end + 4 * N + K), 1);
			}
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn tone(Rate: u32, Secs: f32, Hz: f32) -> Vec<f32> {
		(0..(Rate as f32 * Secs) as usize).map(|I| (I as f32 * Hz * std::f32::consts::TAU / Rate as f32).sin() * 0.5).collect()
	}

	fn noise(N: usize, Level: f32, mut Seed: u32) -> Vec<f32> {
		(0..N)
			.map(|_| {
				Seed ^= Seed << 13;
				Seed ^= Seed >> 17;
				Seed ^= Seed << 5;
				((Seed as f32 / u32::MAX as f32) * 2.0 - 1.0) * Level
			})
			.collect()
	}

	fn encode(Rate: u32, Kbps: u32, Channels: &[&[f32]]) -> (Mp3Encoder, Vec<u8>) {

		let mut E = Mp3Encoder::new(Rate, Channels.len(), Kbps).unwrap();
		let mut Bytes = E.encode(Channels);
		Bytes.extend(E.finish());
		let Info = E.info();
		Bytes[..Info.len()].copy_from_slice(&Info);
		(E, Bytes)

	}

	struct Frame {
		bitrate: usize,
		padding: bool,
		len: usize,
		mid_side: bool,
		main_data_begin: usize,
		blocks: Vec<u8>,
	}

	fn frames(Bytes: &[u8]) -> Vec<Frame> {

		let mut Out = Vec::new();
		let mut At = 0;
		while At + 4 <= Bytes.len() {
			assert_eq!((Bytes[At], Bytes[At + 1]), (0xFF, 0xFB), "a frame header at byte {At}");
			let (Br, Sr, Pad) = ((Bytes[At + 2] >> 4) as usize, ((Bytes[At + 2] >> 2) & 3) as usize, Bytes[At + 2] & 2 != 0);
			let (Mode, Ext) = (Bytes[At + 3] >> 6, (Bytes[At + 3] >> 4) & 3);
			let Channels = if Mode == 3 { 1 } else { 2 };
			let Len = 144_000 * BITRATES[Br] as usize / RATES[Sr] as usize + usize::from(Pad);
			let Side = &Bytes[At + 4..];
			let mut Pos = 0;
			let mut Read = |N: usize| {
				let mut V = 0;
				for _ in 0..N {
					V = V << 1 | u32::from(Side[Pos / 8] >> (7 - Pos % 8) & 1);
					Pos += 1;
				}
				V
			};
			let MainDataBegin = Read(9) as usize;
			Read(if Channels == 1 { 5 } else { 3 } + 4 * Channels);
			let mut Blocks = Vec::new();
			for _ in 0..2 * Channels {
				Read(33);
				if Read(1) == 1 {
					Blocks.push(Read(2) as u8);
					Read(20);
				} else {
					Blocks.push(0u8);
					Read(22);
				}
				Read(3);
			}
			Out.push(Frame { bitrate: Br, padding: Pad, len: Len, mid_side: Mode == 1 && Ext & 2 != 0, main_data_begin: MainDataBegin, blocks: Blocks });
			At += Len;
		}
		assert_eq!(At, Bytes.len(), "the stream ends on a frame's end");
		Out

	}

	#[test]
	fn frames_follow_one_another_at_the_bit_rate_after_an_info_frame() {
		for (Rate, Channels, Kbps) in [(44_100, 2, 256), (48_000, 1, 256), (32_000, 2, 128)] {
			let T = tone(Rate, 1.0, 1000.0);
			let Refs: Vec<&[f32]> = (0..Channels).map(|_| T.as_slice()).collect();
			let (E, Bytes) = encode(Rate, Kbps, &Refs);
			let F = frames(&Bytes);
			let Expect = (Rate as usize).div_ceil(FRAME) + 2;
			assert!((Expect..=Expect + 1).contains(&F.len()), "{Rate} Hz: {} frames", F.len());
			let At = 4 + if Channels == 1 { 17 } else { 32 };
			assert_eq!(&Bytes[At..At + 4], b"Info");
			let Word = |I: usize| u32::from_be_bytes(Bytes[I..I + 4].try_into().unwrap());
			assert_eq!(Word(At + 8) as usize, F.len() - 1, "the Info frame counts the frames of sound");
			assert_eq!(Word(At + 12) as usize, Bytes.len(), "and the bytes");
			assert!(F.iter().all(|X| X.bitrate == E.bitrate_index));
			let Total: usize = F.iter().map(|X| X.len).sum();
			let Secs = (F.len() * FRAME) as f64 / f64::from(Rate);
			let Measured = Total as f64 * 8.0 / Secs / 1000.0;
			assert!((Measured - f64::from(E.kbps())).abs() < 1.0, "{Rate} Hz: {Measured} kbit/s for {}", E.kbps());
			if Rate == 44_100 {
				assert!(F.iter().any(|X| X.padding) && F.iter().any(|X| !X.padding), "44.1 kHz frames are padded now and then");
			}
		}
	}

	#[test]
	fn the_bit_rate_offered_is_the_nearest_to_the_one_asked_for() {

		assert_eq!(BITRATES[bitrate_index(256)], 256);
		assert_eq!(BITRATES[bitrate_index(250)], 256);
		assert_eq!(BITRATES[bitrate_index(240)], 224, "the lower of two as near");
		assert_eq!(BITRATES[bitrate_index(1000)], 320);
		assert_eq!(BITRATES[bitrate_index(8)], 32);
		let T = tone(44_100, 0.2, 440.0);
		assert_eq!(encode(44_100, 192, &[&T]).0.kbps(), 192);

	}

	#[test]
	fn one_channel_at_more_bits_than_it_can_use_keeps_its_frames() {

		let Loud = noise(32_000, 1.0, 0x1234_5678);
		let F = frames(&encode(32_000, 320, &[&Loud]).1);
		assert!(F.iter().all(|x| BITRATES[x.bitrate] == 320));

	}

	#[test]
	fn a_stream_taken_in_pieces_is_the_same_stream() {

		let S = noise(30_000, 0.5, 5);
		let Whole = encode(44_100, 128, &[&S, &S]).1;
		let mut E = Mp3Encoder::new(44_100, 2, 128).unwrap();
		let mut Bytes = Vec::new();
		for Piece in S.chunks(1000) {
			Bytes.extend(E.encode(&[Piece, Piece]));
		}
		Bytes.extend(E.finish());
		let Info = E.info();
		Bytes[..Info.len()].copy_from_slice(&Info);
		assert!(Bytes == Whole, "the checksum of the pieces included");

	}

	#[test]
	fn what_mp3_cannot_hold_is_refused() {

		assert!(Mp3Encoder::new(96_000, 2, 256).is_err());
		assert!(Mp3Encoder::new(44_100, 6, 256).is_err());
		assert!(Mp3Encoder::new(44_100, 1, 256).is_ok());

	}

	#[test]
	fn silence_and_a_loud_noise_both_fit_their_frames() {

		let Quiet = vec![0.0f32; 48_000];
		frames(&encode(48_000, 128, &[&Quiet, &Quiet]).1);
		let Loud = noise(48_000, 1.0, 0x1234_5678);
		frames(&encode(48_000, 128, &[&Loud, &Loud]).1);
		let Other = noise(48_000, 1.0, 0x0BAD_F00D);
		frames(&encode(48_000, 32, &[&Loud, &Other]).1);

	}

	#[test]
	fn an_attack_gets_short_blocks_and_a_steady_tone_does_not() {

		let Rate = 44_100;
		let Steady = tone(Rate, 1.0, 440.0);
		let (_, Bytes) = encode(Rate, 256, &[&Steady]);
		let F = frames(&Bytes);
		assert!(F[3..F.len() - 3].iter().all(|F| F.blocks.iter().all(|&b| b == 0u8)), "a steady tone stays in long blocks");
		let mut Burst = vec![0.0f32; 22_050];
		Burst.extend(noise(4410, 0.8, 7));
		Burst.extend(vec![0.0f32; 22_050]);
		let (_, Bytes) = encode(Rate, 256, &[&Burst]);
		let Blocks: Vec<u8> = frames(&Bytes).iter().flat_map(|F| F.blocks.clone()).collect();
		assert!(Blocks.contains(&2u8), "{Blocks:?}");
		for Pair in Blocks.windows(2) {
			let IsOk = match Pair[0] {
				0u8 | 3u8 => matches!(Pair[1], 0u8 | 1u8),
				1u8 => Pair[1] == 2u8,
				_ => matches!(Pair[1], 2u8 | 3u8),
			};
			assert!(IsOk, "{Pair:?} in {Blocks:?}");
		}

	}

	#[test]
	fn the_same_sound_in_both_channels_is_written_as_mid_and_side() {

		let A = noise(44_100, 0.3, 11);
		let b = noise(44_100, 0.3, 12);
		let Centred = encode(44_100, 128, &[&A, &A]).1;
		assert!(frames(&Centred)[1..].iter().all(|f| f.mid_side), "the side is silence");
		let Apart = encode(44_100, 128, &[&A, &b]).1;
		assert!(frames(&Apart)[1..].iter().all(|f| !f.mid_side), "two unrelated sounds stay left and right");

	}

	#[test]
	fn easy_frames_leave_bits_to_the_reservoir() {

		let mut S = tone(44_100, 0.5, 440.0);
		S.extend(noise(22_050, 0.5, 3));
		let (E, Bytes) = encode(44_100, 128, &[&S, &S]);
		let F = frames(&Bytes);
		assert!(F.iter().any(|x| x.main_data_begin > 0), "the reservoir is used");
		assert!(F.iter().all(|x| x.main_data_begin <= E.resv_max));
		assert_eq!(F[1].main_data_begin, 0, "the first frame has nothing to borrow");

	}

	#[test]
	fn the_info_frame_tells_decoders_what_to_cut() {

		for (Rate, Channels, Kbps, N) in [(44_100, 2, 256, 44_100), (48_000, 1, 128, 1000), (32_000, 2, 320, 0)] {
			let T = tone(Rate, N as f32 / Rate as f32, 440.0);
			let Refs: Vec<&[f32]> = (0..Channels).map(|_| T.as_slice()).collect();
			let (E, Bytes) = encode(Rate, Kbps, &Refs);
			let F = frames(&Bytes);
			let Lame = 4 + if Channels == 1 { 17 } else { 32 } + INFO_LEN;
			assert_eq!(&Bytes[Lame..Lame + 9], TAG_ENCODER);
			assert!(TAG_ENCODER.starts_with(b"LAME"), "decoders read the delay only after these four letters");
			let Trim = u32::from_be_bytes([0, Bytes[Lame + 21], Bytes[Lame + 22], Bytes[Lame + 23]]);
			let (Delay, Padding) = (u64::from(Trim >> 12), u64::from(Trim & 0xFFF));
			assert_eq!(Delay, 528u64);
			assert_eq!((F.len() as u64 - 1) * FRAME as u64 - Delay - Padding, N as u64, "{Rate} Hz");
			assert!(Bytes[Lame + 9..Lame + 21].iter().chain(&Bytes[Lame + 24..Lame + 28]).all(|&b| b == 0), "{Rate} Hz");
			assert_eq!(u32::from_be_bytes(Bytes[Lame + 28..Lame + 32].try_into().unwrap()) as usize, Bytes.len());
			assert_eq!(crc16(0, &Bytes[E.info_len..]).to_be_bytes(), Bytes[Lame + 32..Lame + 34], "the sound's checksum");
			assert_eq!(crc16(0, &Bytes[..Lame + 34]).to_be_bytes(), Bytes[Lame + 34..Lame + 36], "the tag's checksum");
		}
		assert_eq!(crc16(0, b"123456789"), 0xBB3D);

	}

	#[test]
	fn a_low_bit_rate_gets_an_info_frame_large_enough() {

		let T = tone(48_000, 0.2, 440.0);
		let (E, Bytes) = encode(48_000, 32, &[&T]);
		let F = frames(&Bytes);
		assert!(F[0].bitrate > E.bitrate_index && F[0].len >= 4 + 17 + INFO_LEN + 36usize);
		assert!(F[1..].iter().all(|x| x.bitrate == E.bitrate_index && x.len == 96));

	}
}
