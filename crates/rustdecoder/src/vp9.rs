use crate::bits::BitReader;
use crate::{Error, Result};

pub fn split_superframe(Data: &[u8]) -> Result<Vec<&[u8]>> {

	let Some(&Last) = Data.last() else { return Ok(Vec::new()) };
	if Last & 0xe0 == 0xc0 {
		let Frames = (Last & 7) as usize + 1;
		let Mag = ((Last >> 3) & 3) as usize + 1;
		let Index = 2 + Mag * Frames;
		if Data.len() >= Index && Data[Data.len() - Index] == Last {
			let Body = Data.len() - Index;
			let mut Out = Vec::with_capacity(Frames);
			let mut P = 0usize;
			let Sizes = &Data[Body + 1..Data.len() - 1];
			for I in 0..Frames {
				let mut N = 0usize;
				for K in 0..Mag {
					N |= (Sizes[I * Mag + K] as usize) << (8 * K);
				}
				if P + N > Body {
					return Err(Error::Invalid("VP9 superframe index runs past the packet"));
				}
				if N > 0 {
					Out.push(&Data[P..P + N]);
				}
				P += N;
			}
			return Ok(Out);
		}
	}
	Ok(vec![Data])

}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Segmentation {
	pub enabled: bool,
	pub update_map: bool,
	pub temporal_update: bool,
	pub abs_delta: bool,
	pub tree_probs: [u8; 7],
	pub pred_probs: [u8; 3],
	pub feature_data: [[i16; 4]; 8],
	pub feature_enabled: [[bool; 4]; 8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
	pub profile: u8,
	pub show_existing: Option<u8>,
	pub key_frame: bool,
	pub show_frame: bool,
	pub error_resilient: bool,
	pub intra_only: bool,
	pub reset_frame_context: u8,
	pub refresh_frame_flags: u8,
	pub ref_frame_idx: [u8; 3],
	pub sign_bias: [bool; 4],
	pub allow_high_precision_mv: bool,
	pub interp_filter: u8,
	pub refresh_frame_context: bool,
	pub frame_parallel_decoding: bool,
	pub frame_context_idx: u8,
	pub width: u32,
	pub height: u32,
	pub bit_depth: u8,
	pub subsampling_x: bool,
	pub subsampling_y: bool,
	pub color_space: u8,
	pub full_range: bool,
	pub filter_level: u8,
	pub sharpness: u8,
	pub lf_delta_enabled: bool,
	pub lf_delta_update: bool,
	pub ref_deltas: [i8; 4],
	pub mode_deltas: [i8; 2],
	pub base_qindex: u8,
	pub y_dc_delta_q: i8,
	pub uv_dc_delta_q: i8,
	pub uv_ac_delta_q: i8,
	pub seg: Segmentation,
	pub log2_tile_cols: u8,
	pub log2_tile_rows: u8,
	pub compressed_header_size: u16,
	pub uncompressed_size: u32,
}

impl Header {
	pub fn is_intra(&self) -> bool {
		self.key_frame || self.intra_only
	}
}

#[derive(Debug, Clone)]
pub struct Parser {
	pub ref_dims: [(u32, u32); 8],
	ref_deltas: [i8; 4],
	mode_deltas: [i8; 2],
	seg: Segmentation,
	bit_depth: u8,
	subsampling: (bool, bool),
	color_space: u8,
	full_range: bool,
	have_color: bool,
}

impl Default for Parser {
	fn default() -> Self {
		Self::new()
	}
}

const SYNC: [u32; 3] = [0x49, 0x83, 0x42];

fn su(B: &mut BitReader, N: u32) -> Result<i32> {

	let V = B.bits(N)? as i32;
	Ok(if B.flag()? { -V } else { V })

}

impl Parser {
	pub fn new() -> Self {
		Self { ref_dims: [(0, 0); 8], ref_deltas: [1, 0, -1, -1], mode_deltas: [0; 2], seg: Segmentation::default(), bit_depth: 8, subsampling: (true, true), color_space: 2, full_range: false, have_color: false }
	}

	pub fn reset(&mut self) {
		*self = Self::new();
	}

	pub fn refresh(&mut self, Flags: u8, W: u32, H: u32) {
		for (I, D) in self.ref_dims.iter_mut().enumerate() {
			if Flags >> I & 1 != 0 {
				*D = (W, H);
			}
		}
	}

	fn past_independence(&mut self) {

		self.seg.feature_data = [[0; 4]; 8];
		self.seg.feature_enabled = [[false; 4]; 8];
		self.seg.abs_delta = false;
		self.ref_deltas = [1, 0, -1, -1];
		self.mode_deltas = [0; 2];

	}

	fn color_config(&mut self, B: &mut BitReader, Profile: u8) -> Result<()> {

		self.bit_depth = if Profile >= 2 { if B.flag()? { 12 } else { 10 } } else { 8 };
		self.color_space = B.bits(3)? as u8;
		if self.color_space != 7 {
			self.full_range = B.flag()?;
			if Profile == 1 || Profile == 3 {
				self.subsampling = (B.flag()?, B.flag()?);
				B.flag()?;
			} else {
				self.subsampling = (true, true);
			}
		} else if Profile == 1 || Profile == 3 {
			self.full_range = true;
			self.subsampling = (false, false);
			B.flag()?;
		} else {
			return Err(Error::Invalid("VP9 RGB in profile 0 or 2"));
		}
		self.have_color = true;
		Ok(())

	}

	pub fn parse(&mut self, Data: &[u8]) -> Result<Header> {

		let mut B = BitReader::new(Data);
		if B.bits(2)? != 2 {
			return Err(Error::Invalid("VP9 frame marker"));
		}
		let Low = B.bits(1)?;
		let High = B.bits(1)?;
		let Profile = (High << 1 | Low) as u8;
		if Profile == 3 && B.flag()? {
			return Err(Error::Unsupported("VP9 profile with reserved bit"));
		}
		let mut H = Header {
			profile: Profile,
			show_existing: None,
			key_frame: false,
			show_frame: true,
			error_resilient: false,
			intra_only: false,
			reset_frame_context: 0,
			refresh_frame_flags: 0,
			ref_frame_idx: [0; 3],
			sign_bias: [false; 4],
			allow_high_precision_mv: false,
			interp_filter: 0,
			refresh_frame_context: false,
			frame_parallel_decoding: true,
			frame_context_idx: 0,
			width: 0,
			height: 0,
			bit_depth: self.bit_depth,
			subsampling_x: self.subsampling.0,
			subsampling_y: self.subsampling.1,
			color_space: self.color_space,
			full_range: self.full_range,
			filter_level: 0,
			sharpness: 0,
			lf_delta_enabled: false,
			lf_delta_update: false,
			ref_deltas: self.ref_deltas,
			mode_deltas: self.mode_deltas,
			base_qindex: 0,
			y_dc_delta_q: 0,
			uv_dc_delta_q: 0,
			uv_ac_delta_q: 0,
			seg: self.seg,
			log2_tile_cols: 0,
			log2_tile_rows: 0,
			compressed_header_size: 0,
			uncompressed_size: 0,
		};
		if B.flag()? {
			let Idx = B.bits(3)? as u8;
			let (W, Hh) = self.ref_dims[Idx as usize];
			if W == 0 {
				return Err(Error::Invalid("VP9 show_existing_frame of an empty slot"));
			}
			H.show_existing = Some(Idx);
			H.width = W;
			H.height = Hh;
			H.uncompressed_size = (B.position() as u32).div_ceil(8);
			return Ok(H);
		}
		H.key_frame = !B.flag()?;
		H.show_frame = B.flag()?;
		H.error_resilient = B.flag()?;
		if H.key_frame {
			self.sync(&mut B)?;
			self.color_config(&mut B, Profile)?;
			Self::frame_size(&mut B, &mut H)?;
			Self::render_size(&mut B)?;
			H.refresh_frame_flags = 0xff;
		} else {
			H.intra_only = if H.show_frame { false } else { B.flag()? };
			H.reset_frame_context = if H.error_resilient { 0 } else { B.bits(2)? as u8 };
			if H.intra_only {
				self.sync(&mut B)?;
				if Profile > 0 {
					self.color_config(&mut B, Profile)?;
				} else {
					self.color_space = 1;
					self.subsampling = (true, true);
					self.bit_depth = 8;
					self.have_color = true;
				}
				H.refresh_frame_flags = B.bits(8)? as u8;
				Self::frame_size(&mut B, &mut H)?;
				Self::render_size(&mut B)?;
			} else {
				if !self.have_color {
					return Err(Error::Invalid("VP9 inter frame before any key frame"));
				}
				H.refresh_frame_flags = B.bits(8)? as u8;
				for I in 0..3 {
					H.ref_frame_idx[I] = B.bits(3)? as u8;
					H.sign_bias[I + 1] = B.flag()?;
				}
				let mut Found = false;
				for I in 0..3 {
					if B.flag()? {
						let (W, Hh) = self.ref_dims[H.ref_frame_idx[I] as usize];
						if W == 0 {
							return Err(Error::Invalid("VP9 frame sized from an empty reference slot"));
						}
						H.width = W;
						H.height = Hh;
						Found = true;
						break;
					}
				}
				if !Found {
					Self::frame_size(&mut B, &mut H)?;
				}
				Self::render_size(&mut B)?;
				H.allow_high_precision_mv = B.flag()?;
				H.interp_filter = if B.flag()? { 4 } else { B.bits(2)? as u8 };
			}
		}
		H.bit_depth = self.bit_depth;
		H.subsampling_x = self.subsampling.0;
		H.subsampling_y = self.subsampling.1;
		H.color_space = self.color_space;
		H.full_range = self.full_range;
		if !H.error_resilient {
			H.refresh_frame_context = B.flag()?;
			H.frame_parallel_decoding = B.flag()?;
		}
		H.frame_context_idx = B.bits(2)? as u8;
		if H.is_intra() || H.error_resilient {
			self.past_independence();
			H.frame_context_idx = 0;
		}
		H.filter_level = B.bits(6)? as u8;
		H.sharpness = B.bits(3)? as u8;
		H.lf_delta_enabled = B.flag()?;
		if H.lf_delta_enabled {
			H.lf_delta_update = B.flag()?;
			if H.lf_delta_update {
				for I in 0..4 {
					if B.flag()? {
						self.ref_deltas[I] = su(&mut B, 6)? as i8;
					}
				}
				for I in 0..2 {
					if B.flag()? {
						self.mode_deltas[I] = su(&mut B, 6)? as i8;
					}
				}
			}
		}
		H.ref_deltas = self.ref_deltas;
		H.mode_deltas = self.mode_deltas;
		H.base_qindex = B.bits(8)? as u8;
		let Delta = |B: &mut BitReader| -> Result<i8> { Ok(if B.flag()? { su(B, 4)? as i8 } else { 0 }) };
		H.y_dc_delta_q = Delta(&mut B)?;
		H.uv_dc_delta_q = Delta(&mut B)?;
		H.uv_ac_delta_q = Delta(&mut B)?;
		self.seg.enabled = B.flag()?;
		self.seg.update_map = false;
		self.seg.temporal_update = false;
		if self.seg.enabled {
			self.seg.update_map = B.flag()?;
			if self.seg.update_map {
				for I in 0..7 {
					self.seg.tree_probs[I] = if B.flag()? { B.bits(8)? as u8 } else { 255 };
				}
				self.seg.temporal_update = B.flag()?;
				for I in 0..3 {
					self.seg.pred_probs[I] = if self.seg.temporal_update && B.flag()? { B.bits(8)? as u8 } else { 255 };
				}
			}
			if B.flag()? {
				self.seg.abs_delta = B.flag()?;
				self.seg.feature_data = [[0; 4]; 8];
				self.seg.feature_enabled = [[false; 4]; 8];
				const BITS: [u32; 4] = [8, 6, 2, 0];
				const SIGNED: [bool; 4] = [true, true, false, false];
				for I in 0..8 {
					for J in 0..4 {
						if B.flag()? {
							self.seg.feature_enabled[I][J] = true;
							let mut V = B.bits(BITS[J])? as i16;
							if SIGNED[J] && B.flag()? {
								V = -V;
							}
							self.seg.feature_data[I][J] = V;
						}
					}
				}
			}
		}
		H.seg = self.seg;
		let SbCols = (H.width.div_ceil(8)).div_ceil(8);
		let mut MinLog2 = 0u32;
		while (64u32 << MinLog2) < SbCols {
			MinLog2 += 1;
		}
		let mut MaxLog2 = 1u32;
		while (SbCols >> MaxLog2) >= 4 {
			MaxLog2 += 1;
		}
		MaxLog2 -= 1;
		let mut Cols = MinLog2;
		while Cols < MaxLog2 {
			if B.flag()? {
				Cols += 1;
			} else {
				break;
			}
		}
		H.log2_tile_cols = Cols as u8;
		H.log2_tile_rows = if B.flag()? { 1 + B.bits(1)? as u8 } else { 0 };
		H.compressed_header_size = B.bits(16)? as u16;
		if H.compressed_header_size == 0 {
			return Err(Error::Invalid("VP9 empty compressed header"));
		}
		H.uncompressed_size = (B.position() as u32).div_ceil(8);
		if H.width == 0 || H.height == 0 {
			return Err(Error::Invalid("VP9 frame size"));
		}
		Ok(H)

	}

	fn sync(&self, B: &mut BitReader) -> Result<()> {

		for S in SYNC {
			if B.bits(8)? != S {
				return Err(Error::Invalid("VP9 frame sync code"));
			}
		}
		Ok(())

	}

	fn frame_size(B: &mut BitReader, H: &mut Header) -> Result<()> {

		H.width = B.bits(16)? + 1;
		H.height = B.bits(16)? + 1;
		Ok(())

	}

	fn render_size(B: &mut BitReader) -> Result<()> {

		if B.flag()? {
			B.bits(16)?;
			B.bits(16)?;
		}
		Ok(())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn superframe_index() {

		let mut D = vec![1, 2, 3, 4, 5];
		let Marker = 0xc0 | 1;
		D.extend([Marker, 3, 2, Marker]);
		let F = split_superframe(&D).unwrap();
		assert_eq!(F, vec![&[1u8, 2, 3][..], &[4, 5][..]]);
		assert_eq!(split_superframe(&[0x82, 1, 2]).unwrap().len(), 1);
		let mut D = vec![1, 2];
		D.extend([Marker, 9, 9, Marker]);
		assert!(split_superframe(&D).is_err());

	}

	#[test]
	fn show_existing_needs_a_picture() {

		let mut P = Parser::new();
		let Byte = 0b1000_1011u8;
		assert!(P.parse(&[Byte, 0]).is_err());
		P.refresh(0xff, 64, 48);
		let H = P.parse(&[Byte, 0]).unwrap();
		assert_eq!((H.show_existing, H.width, H.height), (Some(3), 64, 48));

	}
}
