use crate::bits::BitReader;
use crate::{Error, Result};

pub const OBU_SEQUENCE_HEADER: u8 = 1;
pub const OBU_TEMPORAL_DELIMITER: u8 = 2;
pub const OBU_FRAME_HEADER: u8 = 3;
pub const OBU_TILE_GROUP: u8 = 4;
pub const OBU_FRAME: u8 = 6;
pub const OBU_REDUNDANT_FRAME_HEADER: u8 = 7;

pub const KEY_FRAME: u8 = 0;
pub const INTER_FRAME: u8 = 1;
pub const INTRA_ONLY_FRAME: u8 = 2;
pub const SWITCH_FRAME: u8 = 3;

#[derive(Debug, Clone, Copy)]
pub struct Obu<'a> {
	pub kind: u8,
	pub layer: Option<(u8, u8)>,
	pub payload: &'a [u8],
}

fn leb128(D: &[u8], Pos: &mut usize) -> Result<u64> {

	let mut V = 0u64;
	for I in 0..8 {
		let B = *D.get(*Pos).ok_or(Error::Invalid("AV1 leb128 cut short"))?;
		*Pos += 1;
		V |= ((B & 0x7f) as u64) << (7 * I);
		if B & 0x80 == 0 {
			return Ok(V);
		}
	}
	Err(Error::Invalid("AV1 leb128 too long"))

}

pub fn split_obus(D: &[u8]) -> Result<Vec<Obu<'_>>> {

	let mut Out = Vec::new();
	let mut P = 0usize;
	while P < D.len() {
		let H = D[P];
		P += 1;
		if H & 0x80 != 0 {
			return Err(Error::Invalid("AV1 OBU forbidden bit set"));
		}
		let Kind = (H >> 3) & 15;
		let Ext = H & 4 != 0;
		let HasSize = H & 2 != 0;
		let mut Layer = None;
		if Ext {
			let E = *D.get(P).ok_or(Error::Invalid("AV1 OBU extension cut short"))?;
			P += 1;
			Layer = Some((E >> 5, (E >> 3) & 3));
		}
		let Size = if HasSize { leb128(D, &mut P)? as usize } else { D.len() - P };
		if Size > D.len() - P {
			return Err(Error::Invalid("AV1 OBU runs past the packet"));
		}
		Out.push(Obu { kind: Kind, layer: Layer, payload: &D[P..P + Size] });
		P += Size;
	}
	Ok(Out)

}

#[derive(Debug, Clone, Default)]
pub struct Sequence {
	pub profile: u8,
	pub still_picture: bool,
	pub reduced_still_picture_header: bool,
	pub operating_point_idc: u16,
	pub decoder_model_info_present: bool,
	pub equal_picture_interval: bool,
	pub buffer_removal_time_length: u32,
	pub frame_presentation_time_length: u32,
	pub decoder_model_present_for_op: Vec<bool>,
	pub operating_point_idcs: Vec<u16>,
	pub frame_width_bits: u32,
	pub frame_height_bits: u32,
	pub max_frame_width: u32,
	pub max_frame_height: u32,
	pub frame_id_numbers_present: bool,
	pub delta_frame_id_length: u32,
	pub additional_frame_id_length: u32,
	pub use_128x128_superblock: bool,
	pub enable_filter_intra: bool,
	pub enable_intra_edge_filter: bool,
	pub enable_interintra_compound: bool,
	pub enable_masked_compound: bool,
	pub enable_warped_motion: bool,
	pub enable_dual_filter: bool,
	pub enable_order_hint: bool,
	pub enable_jnt_comp: bool,
	pub enable_ref_frame_mvs: bool,
	pub seq_force_screen_content_tools: u8,
	pub seq_force_integer_mv: u8,
	pub order_hint_bits: u32,
	pub enable_superres: bool,
	pub enable_cdef: bool,
	pub enable_restoration: bool,
	pub bit_depth: u8,
	pub mono_chrome: bool,
	pub color_primaries: u8,
	pub transfer_characteristics: u8,
	pub matrix_coefficients: u8,
	pub full_range: bool,
	pub subsampling_x: bool,
	pub subsampling_y: bool,
	pub separate_uv_delta_q: bool,
	pub film_grain_params_present: bool,
}

impl Sequence {
	pub fn num_planes(&self) -> usize {
		if self.mono_chrome { 1 } else { 3 }
	}
}

fn uvlc(R: &mut BitReader) -> Result<u32> {

	let mut Zeros = 0;
	while !R.flag()? {
		Zeros += 1;
		if Zeros >= 32 {
			return Ok(u32::MAX);
		}
	}
	Ok(R.bits(Zeros)? + ((1u64 << Zeros) - 1) as u32)

}

pub fn parse_sequence(Payload: &[u8]) -> Result<Sequence> {

	let mut R = BitReader::new(Payload);
	let mut S = Sequence { profile: R.bits(3)? as u8, ..Default::default() };
	S.still_picture = R.flag()?;
	S.reduced_still_picture_header = R.flag()?;
	if S.reduced_still_picture_header {
		R.skip(5)?;
		S.operating_point_idcs = vec![0];
		S.decoder_model_present_for_op = vec![false];
	} else {
		let TimingInfoPresent = R.flag()?;
		let mut BufferDelayLength = 0;
		if TimingInfoPresent {
			R.skip(64)?;
			S.equal_picture_interval = R.flag()?;
			if S.equal_picture_interval {
				uvlc(&mut R)?;
			}
			S.decoder_model_info_present = R.flag()?;
			if S.decoder_model_info_present {
				BufferDelayLength = R.bits(5)? + 1;
				R.skip(32)?;
				S.buffer_removal_time_length = R.bits(5)? + 1;
				S.frame_presentation_time_length = R.bits(5)? + 1;
			}
		}
		let InitialDisplayDelayPresent = R.flag()?;
		let Cnt = R.bits(5)? + 1;
		for _ in 0..Cnt {
			S.operating_point_idcs.push(R.bits(12)? as u16);
			let Level = R.bits(5)?;
			if Level > 7 {
				R.skip(1)?;
			}
			let mut Present = false;
			if S.decoder_model_info_present {
				Present = R.flag()?;
				if Present {
					R.skip(2 * BufferDelayLength as usize + 1)?;
				}
			}
			S.decoder_model_present_for_op.push(Present);
			if InitialDisplayDelayPresent && R.flag()? {
				R.skip(4)?;
			}
		}
	}
	S.operating_point_idc = S.operating_point_idcs[0];
	S.frame_width_bits = R.bits(4)? + 1;
	S.frame_height_bits = R.bits(4)? + 1;
	S.max_frame_width = R.bits(S.frame_width_bits)? + 1;
	S.max_frame_height = R.bits(S.frame_height_bits)? + 1;
	if !S.reduced_still_picture_header {
		S.frame_id_numbers_present = R.flag()?;
	}
	if S.frame_id_numbers_present {
		S.delta_frame_id_length = R.bits(4)? + 2;
		S.additional_frame_id_length = R.bits(3)? + 1;
	}
	S.use_128x128_superblock = R.flag()?;
	S.enable_filter_intra = R.flag()?;
	S.enable_intra_edge_filter = R.flag()?;
	S.seq_force_screen_content_tools = 2u8;
	S.seq_force_integer_mv = 2u8;
	if !S.reduced_still_picture_header {
		S.enable_interintra_compound = R.flag()?;
		S.enable_masked_compound = R.flag()?;
		S.enable_warped_motion = R.flag()?;
		S.enable_dual_filter = R.flag()?;
		S.enable_order_hint = R.flag()?;
		if S.enable_order_hint {
			S.enable_jnt_comp = R.flag()?;
			S.enable_ref_frame_mvs = R.flag()?;
		}
		if !R.flag()? {
			S.seq_force_screen_content_tools = R.bits(1)? as u8;
		}
		if S.seq_force_screen_content_tools > 0 {
			if !R.flag()? {
				S.seq_force_integer_mv = R.bits(1)? as u8;
			}
		}
		if S.enable_order_hint {
			S.order_hint_bits = R.bits(3)? + 1;
		}
	}
	S.enable_superres = R.flag()?;
	S.enable_cdef = R.flag()?;
	S.enable_restoration = R.flag()?;
	let High = R.flag()?;
	S.bit_depth = if S.profile == 2 && High {
		if R.flag()? { 12 } else { 10 }
	} else if High {
		10
	} else {
		8
	};
	S.mono_chrome = if S.profile == 1 { false } else { R.flag()? };
	S.color_primaries = 2;
	S.transfer_characteristics = 2;
	S.matrix_coefficients = 2;
	if R.flag()? {
		S.color_primaries = R.bits(8)? as u8;
		S.transfer_characteristics = R.bits(8)? as u8;
		S.matrix_coefficients = R.bits(8)? as u8;
	}
	if S.mono_chrome {
		S.full_range = R.flag()?;
		S.subsampling_x = true;
		S.subsampling_y = true;
	} else if S.color_primaries == 1 && S.transfer_characteristics == 13 && S.matrix_coefficients == 0 {
		S.full_range = true;
	} else {
		S.full_range = R.flag()?;
		match S.profile {
			0 => {
				S.subsampling_x = true;
				S.subsampling_y = true;
			}
			1 => {}
			_ => {
				if S.bit_depth == 12 {
					S.subsampling_x = R.flag()?;
					if S.subsampling_x {
						S.subsampling_y = R.flag()?;
					}
				} else {
					S.subsampling_x = true;
				}
			}
		}
		if S.subsampling_x && S.subsampling_y {
			R.skip(2)?;
		}
		S.separate_uv_delta_q = R.flag()?;
	}
	S.film_grain_params_present = R.flag()?;
	Ok(S)

}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilmGrain {
	pub apply_grain: bool,
	pub grain_seed: u16,
	pub scaling_points_y: Vec<(u8, u8)>,
	pub chroma_scaling_from_luma: bool,
	pub scaling_points_cb: Vec<(u8, u8)>,
	pub scaling_points_cr: Vec<(u8, u8)>,
	pub grain_scaling_minus_8: u8,
	pub ar_coeff_lag: u8,
	pub ar_coeffs_y_plus_128: Vec<u8>,
	pub ar_coeffs_cb_plus_128: Vec<u8>,
	pub ar_coeffs_cr_plus_128: Vec<u8>,
	pub ar_coeff_shift_minus_6: u8,
	pub grain_scale_shift: u8,
	pub cb_mult: u8,
	pub cb_luma_mult: u8,
	pub cb_offset: u16,
	pub cr_mult: u8,
	pub cr_luma_mult: u8,
	pub cr_offset: u16,
	pub overlap_flag: bool,
	pub clip_to_restricted_range: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segmentation {
	pub enabled: bool,
	pub update_map: bool,
	pub temporal_update: bool,
	pub update_data: bool,
	pub feature_enabled: [[bool; 8]; 8],
	pub feature_data: [[i16; 8]; 8],
}

impl Default for Segmentation {
	fn default() -> Self {
		Self { enabled: false, update_map: false, temporal_update: false, update_data: false, feature_enabled: [[false; 8]; 8], feature_data: [[0; 8]; 8] }
	}
}

#[derive(Debug, Clone)]
pub struct SlotState {
	pub valid: bool,
	pub frame_id: u32,
	pub upscaled_width: u32,
	pub frame_width: u32,
	pub frame_height: u32,
	pub render_width: u32,
	pub render_height: u32,
	pub frame_type: u8,
	pub order_hint: u32,
	pub saved_order_hints: [u32; 8],
	pub gm_params: [[i32; 6]; 8],
	pub ref_deltas: [i8; 8],
	pub mode_deltas: [i8; 2],
	pub seg: Segmentation,
	pub film_grain: FilmGrain,
	pub showable: bool,
	pub bit_depth: u8,
}

fn identity_gm() -> [[i32; 6]; 8] {

	let mut G = [[0i32; 6]; 8];
	for R in G.iter_mut() {
		R[2] = 1 << 16i32;
		R[5] = 1 << 16i32;
	}
	G

}

const DEFAULT_REF_DELTAS: [i8; 8] = [1, 0, 0, 0, -1, 0, -1, -1];

impl Default for SlotState {
	fn default() -> Self {
		Self {
			valid: false,
			frame_id: 0,
			upscaled_width: 0,
			frame_width: 0,
			frame_height: 0,
			render_width: 0,
			render_height: 0,
			frame_type: 0,
			order_hint: 0,
			saved_order_hints: [0; 8],
			gm_params: identity_gm(),
			ref_deltas: DEFAULT_REF_DELTAS,
			mode_deltas: [0; 2],
			seg: Segmentation::default(),
			film_grain: FilmGrain::default(),
			showable: false,
			bit_depth: 8,
		}
	}
}

#[derive(Debug, Clone)]
pub struct Header {
	pub show_existing_frame: bool,
	pub frame_to_show: u8,
	pub frame_type: u8,
	pub frame_is_intra: bool,
	pub show_frame: bool,
	pub showable_frame: bool,
	pub error_resilient_mode: bool,
	pub disable_cdf_update: bool,
	pub allow_screen_content_tools: bool,
	pub force_integer_mv: bool,
	pub frame_size_override_flag: bool,
	pub order_hint: u32,
	pub primary_ref_frame: u8,
	pub refresh_frame_flags: u8,
	pub ref_frame_idx: [u8; 7],
	pub allow_high_precision_mv: bool,
	pub use_ref_frame_mvs: bool,
	pub allow_intrabc: bool,
	pub is_motion_mode_switchable: bool,
	pub interpolation_filter: u8,
	pub disable_frame_end_update_cdf: bool,
	pub upscaled_width: u32,
	pub frame_width: u32,
	pub frame_height: u32,
	pub render_width: u32,
	pub render_height: u32,
	pub use_superres: bool,
	pub superres_denom: u32,
	pub mi_cols: u32,
	pub mi_rows: u32,
	pub tile_cols: u32,
	pub tile_rows: u32,
	pub tile_cols_log2: u32,
	pub tile_rows_log2: u32,
	pub tile_widths_sb: Vec<u32>,
	pub tile_heights_sb: Vec<u32>,
	pub context_update_tile_id: u32,
	pub tile_size_bytes: u32,
	pub base_q_idx: u8,
	pub delta_q_y_dc: i8,
	pub delta_q_u_dc: i8,
	pub delta_q_u_ac: i8,
	pub delta_q_v_dc: i8,
	pub delta_q_v_ac: i8,
	pub using_qmatrix: bool,
	pub qm_y: u8,
	pub qm_u: u8,
	pub qm_v: u8,
	pub seg: Segmentation,
	pub delta_q_present: bool,
	pub delta_q_res: u8,
	pub delta_lf_present: bool,
	pub delta_lf_res: u8,
	pub delta_lf_multi: bool,
	pub coded_lossless: bool,
	pub loop_filter_level: [u8; 4],
	pub sharpness: u8,
	pub lf_delta_enabled: bool,
	pub lf_delta_update: bool,
	pub ref_deltas: [i8; 8],
	pub mode_deltas: [i8; 2],
	pub cdef_damping_minus_3: u8,
	pub cdef_bits: u8,
	pub cdef_y_pri: [u8; 8],
	pub cdef_y_sec: [u8; 8],
	pub cdef_uv_pri: [u8; 8],
	pub cdef_uv_sec: [u8; 8],
	pub lr_type: [u8; 3],
	pub lr_unit_shift: u8,
	pub lr_uv_shift: u8,
	pub uses_lr: bool,
	pub tx_mode: u8,
	pub reference_select: bool,
	pub skip_mode_present: bool,
	pub allow_warped_motion: bool,
	pub reduced_tx_set: bool,
	pub gm_type: [u8; 8],
	pub gm_params: [[i32; 6]; 8],
	pub film_grain: FilmGrain,
	pub order_hints: [u32; 8],
	pub header_bytes: usize,
}

#[derive(Clone)]
pub struct Parser {
	pub seq: Option<Sequence>,
	pub slots: [SlotState; 8],
	pub temporal_id: u8,
	pub spatial_id: u8,
	current_frame_id: u32,
}

impl Default for Parser {
	fn default() -> Self {
		Self::new()
	}
}

fn tile_log2(Blk: u32, Target: u32) -> u32 {

	let mut K = 0;
	while (Blk << K) < Target {
		K += 1;
	}
	K

}

fn ns(R: &mut BitReader, N: u32) -> Result<u32> {

	let W = 32 - N.leading_zeros();
	let M = (1u32 << W) - N;
	let V = R.bits(W - 1)?;
	if V < M {
		return Ok(V);
	}
	let Extra = R.bits(1)?;
	Ok((V << 1) - M + Extra)

}

fn su(R: &mut BitReader, N: u32) -> Result<i32> {

	let V = R.bits(N)? as i32;
	let Sign = 1 << (N - 1);
	Ok(if V & Sign != 0 { V - 2 * Sign } else { V })

}

fn inverse_recenter(R: i32, V: i32) -> i32 {
	if V > 2 * R {
		V
	} else if V & 1 != 0 {
		R - ((V + 1) >> 1)
	} else {
		R + (V >> 1)
	}
}

fn decode_subexp(R: &mut BitReader, NumSyms: i32) -> Result<i32> {

	let (mut I, mut Mk, K) = (0, 0, 3);
	loop {
		let B2 = if I != 0 { K + I - 1 } else { K };
		let A = 1 << B2;
		if NumSyms <= Mk + 3 * A {
			return Ok(ns(R, (NumSyms - Mk) as u32)? as i32 + Mk);
		}
		if R.flag()? {
			I += 1;
			Mk += A;
		} else {
			return Ok(R.bits(B2 as u32)? as i32 + Mk);
		}
	}

}

fn decode_unsigned_subexp_with_ref(R: &mut BitReader, Mx: i32, Rf: i32) -> Result<i32> {

	let V = decode_subexp(R, Mx)?;
	Ok(if (Rf << 1) <= Mx { inverse_recenter(Rf, V) } else { Mx - 1 - inverse_recenter(Mx - 1 - Rf, V) })

}

fn decode_signed_subexp_with_ref(R: &mut BitReader, Low: i32, High: i32, Rf: i32) -> Result<i32> {
	Ok(decode_unsigned_subexp_with_ref(R, High - Low, Rf - Low)? + Low)
}

impl Parser {
	pub fn new() -> Self {
		Self { seq: None, slots: Default::default(), temporal_id: 0, spatial_id: 0, current_frame_id: 0 }
	}

	pub fn reset(&mut self) {
		self.slots = Default::default();
	}

	fn rel_dist(&self, A: u32, B: u32) -> i32 {

		let S = self.seq.as_ref().unwrap();
		if !S.enable_order_hint {
			return 0;
		}
		let Diff = A as i32 - B as i32;
		let M = 1i32 << (S.order_hint_bits - 1);
		(Diff & (M - 1)) - (Diff & M)

	}

	pub fn parse_frame_header(&mut self, Payload: &[u8]) -> Result<Header> {

		let Seq = self.seq.clone().ok_or(Error::Invalid("AV1 frame before the sequence header"))?;
		let mut R = BitReader::new(Payload);
		let IdLen = Seq.additional_frame_id_length + Seq.delta_frame_id_length;
		let mut H = Header {
			show_existing_frame: false,
			frame_to_show: 0,
			frame_type: KEY_FRAME,
			frame_is_intra: true,
			show_frame: true,
			showable_frame: false,
			error_resilient_mode: false,
			disable_cdf_update: false,
			allow_screen_content_tools: false,
			force_integer_mv: false,
			frame_size_override_flag: false,
			order_hint: 0,
			primary_ref_frame: 7u8,
			refresh_frame_flags: 0,
			ref_frame_idx: [0; 7],
			allow_high_precision_mv: false,
			use_ref_frame_mvs: false,
			allow_intrabc: false,
			is_motion_mode_switchable: false,
			interpolation_filter: 0,
			disable_frame_end_update_cdf: true,
			upscaled_width: 0,
			frame_width: 0,
			frame_height: 0,
			render_width: 0,
			render_height: 0,
			use_superres: false,
			superres_denom: 8,
			mi_cols: 0,
			mi_rows: 0,
			tile_cols: 1,
			tile_rows: 1,
			tile_cols_log2: 0,
			tile_rows_log2: 0,
			tile_widths_sb: vec![],
			tile_heights_sb: vec![],
			context_update_tile_id: 0,
			tile_size_bytes: 4,
			base_q_idx: 0,
			delta_q_y_dc: 0,
			delta_q_u_dc: 0,
			delta_q_u_ac: 0,
			delta_q_v_dc: 0,
			delta_q_v_ac: 0,
			using_qmatrix: false,
			qm_y: 0,
			qm_u: 0,
			qm_v: 0,
			seg: Segmentation::default(),
			delta_q_present: false,
			delta_q_res: 0,
			delta_lf_present: false,
			delta_lf_res: 0,
			delta_lf_multi: false,
			coded_lossless: false,
			loop_filter_level: [0; 4],
			sharpness: 0,
			lf_delta_enabled: false,
			lf_delta_update: false,
			ref_deltas: DEFAULT_REF_DELTAS,
			mode_deltas: [0; 2],
			cdef_damping_minus_3: 0,
			cdef_bits: 0,
			cdef_y_pri: [0; 8],
			cdef_y_sec: [0; 8],
			cdef_uv_pri: [0; 8],
			cdef_uv_sec: [0; 8],
			lr_type: [0; 3],
			lr_unit_shift: 0,
			lr_uv_shift: 0,
			uses_lr: false,
			tx_mode: 0,
			reference_select: false,
			skip_mode_present: false,
			allow_warped_motion: false,
			reduced_tx_set: false,
			gm_type: [0; 8],
			gm_params: identity_gm(),
			film_grain: FilmGrain::default(),
			order_hints: [0; 8],
			header_bytes: 0,
		};
		let AllFrames = 0xffu8;
		if Seq.reduced_still_picture_header {
			H.frame_type = KEY_FRAME;
			H.show_frame = true;
		} else {
			H.show_existing_frame = R.flag()?;
			if H.show_existing_frame {
				H.frame_to_show = R.bits(3)? as u8;
				if Seq.decoder_model_info_present && !Seq.equal_picture_interval {
					R.skip(Seq.frame_presentation_time_length as usize)?;
				}
				if Seq.frame_id_numbers_present {
					R.skip(IdLen as usize)?;
				}
				let Slot = &self.slots[H.frame_to_show as usize];
				if !Slot.valid {
					return Err(Error::Invalid("AV1 show_existing_frame of an empty slot"));
				}
				H.frame_type = Slot.frame_type;
				H.show_frame = true;
				H.upscaled_width = Slot.upscaled_width;
				H.frame_width = Slot.frame_width;
				H.frame_height = Slot.frame_height;
				if H.frame_type == KEY_FRAME {
					H.refresh_frame_flags = AllFrames;
				}
				if Seq.film_grain_params_present {
					H.film_grain = Slot.film_grain.clone();
				}
				H.header_bytes = R.position().div_ceil(8);
				return Ok(H);
			}
			H.frame_type = R.bits(2)? as u8;
			H.frame_is_intra = H.frame_type == INTRA_ONLY_FRAME || H.frame_type == KEY_FRAME;
			H.show_frame = R.flag()?;
			if H.show_frame && Seq.decoder_model_info_present && !Seq.equal_picture_interval {
				R.skip(Seq.frame_presentation_time_length as usize)?;
			}
			H.showable_frame = if H.show_frame { H.frame_type != KEY_FRAME } else { R.flag()? };
			H.error_resilient_mode = if H.frame_type == SWITCH_FRAME || (H.frame_type == KEY_FRAME && H.show_frame) { true } else { R.flag()? };
		}
		H.frame_is_intra = H.frame_type == INTRA_ONLY_FRAME || H.frame_type == KEY_FRAME;
		if H.frame_type == KEY_FRAME && H.show_frame {
			for S in self.slots.iter_mut() {
				S.valid = false;
				S.order_hint = 0;
			}
		}
		H.disable_cdf_update = R.flag()?;
		H.allow_screen_content_tools = if Seq.seq_force_screen_content_tools == 2u8 { R.flag()? } else { Seq.seq_force_screen_content_tools != 0 };
		if H.allow_screen_content_tools {
			H.force_integer_mv = if Seq.seq_force_integer_mv == 2u8 { R.flag()? } else { Seq.seq_force_integer_mv != 0 };
		}
		if Seq.frame_id_numbers_present {
			self.current_frame_id = R.bits(IdLen)?;
		}
		H.frame_size_override_flag = if H.frame_type == SWITCH_FRAME {
			true
		} else if Seq.reduced_still_picture_header {
			false
		} else {
			R.flag()?
		};
		H.order_hint = R.bits(Seq.order_hint_bits)?;
		H.primary_ref_frame = if H.frame_is_intra || H.error_resilient_mode { 7u8 } else { R.bits(3)? as u8 };
		if Seq.decoder_model_info_present && R.flag()? {
			for Op in 0..Seq.operating_point_idcs.len() {
				if Seq.decoder_model_present_for_op[Op] {
					let Idc = Seq.operating_point_idcs[Op];
					let InT = (Idc >> self.temporal_id) & 1 != 0;
					let InS = (Idc >> (self.spatial_id + 8)) & 1 != 0;
					if Idc == 0 || (InT && InS) {
						R.skip(Seq.buffer_removal_time_length as usize)?;
					}
				}
			}
		}
		H.refresh_frame_flags = if H.frame_type == SWITCH_FRAME || (H.frame_type == KEY_FRAME && H.show_frame) { AllFrames } else { R.bits(8)? as u8 };
		if (!H.frame_is_intra || H.refresh_frame_flags != AllFrames) && H.error_resilient_mode && Seq.enable_order_hint {
			for I in 0..8 {
				let Hint = R.bits(Seq.order_hint_bits)?;
				if Hint != self.slots[I].order_hint || !self.slots[I].valid {
					self.slots[I].valid = false;
					self.slots[I].order_hint = Hint;
				}
			}
		}
		if H.frame_type == KEY_FRAME || H.frame_type == INTRA_ONLY_FRAME {
			self.frame_size(&Seq, &mut H, &mut R)?;
			self.render_size(&mut H, &mut R)?;
			if H.allow_screen_content_tools && H.upscaled_width == H.frame_width {
				H.allow_intrabc = R.flag()?;
			}
		} else {
			let mut ShortSignaling = false;
			if Seq.enable_order_hint {
				ShortSignaling = R.flag()?;
				if ShortSignaling {
					let Last = R.bits(3)? as usize;
					let Gold = R.bits(3)? as usize;
					H.ref_frame_idx = self.set_frame_refs(&Seq, H.order_hint, Last, Gold);
				}
			}
			for I in 0..7 {
				if !ShortSignaling {
					H.ref_frame_idx[I] = R.bits(3)? as u8;
				}
				if Seq.frame_id_numbers_present {
					R.skip(Seq.delta_frame_id_length as usize)?;
				}
			}
			for I in 0..7 {
				if !self.slots[H.ref_frame_idx[I] as usize].valid {
					return Err(Error::Invalid("AV1 frame refers to an empty slot"));
				}
			}
			if H.frame_size_override_flag && !H.error_resilient_mode {
				let mut Found = false;
				for I in 0..7 {
					if R.flag()? {
						let S = &self.slots[H.ref_frame_idx[I] as usize];
						H.upscaled_width = S.upscaled_width;
						H.frame_width = H.upscaled_width;
						H.frame_height = S.frame_height;
						H.render_width = S.render_width;
						H.render_height = S.render_height;
						Found = true;
						break;
					}
				}
				if Found {
					self.superres_params(&Seq, &mut H, &mut R)?;
					Self::compute_image_size(&mut H);
				} else {
					self.frame_size(&Seq, &mut H, &mut R)?;
					self.render_size(&mut H, &mut R)?;
				}
			} else {
				self.frame_size(&Seq, &mut H, &mut R)?;
				self.render_size(&mut H, &mut R)?;
			}
			H.allow_high_precision_mv = if H.force_integer_mv { false } else { R.flag()? };
			H.interpolation_filter = if R.flag()? { 4 } else { R.bits(2)? as u8 };
			H.is_motion_mode_switchable = R.flag()?;
			H.use_ref_frame_mvs = if H.error_resilient_mode || !Seq.enable_ref_frame_mvs { false } else { R.flag()? };
			for I in 0..7 {
				H.order_hints[I + 1] = self.slots[H.ref_frame_idx[I] as usize].order_hint;
			}
		}
		H.disable_frame_end_update_cdf = if Seq.reduced_still_picture_header || H.disable_cdf_update { true } else { R.flag()? };

		let mut PrevGm = identity_gm();
		if H.primary_ref_frame == 7u8 {
			H.ref_deltas = DEFAULT_REF_DELTAS;
			H.mode_deltas = [0; 2];
			H.lf_delta_enabled = true;
		} else {
			let S = &self.slots[H.ref_frame_idx[H.primary_ref_frame as usize] as usize];
			PrevGm = S.gm_params;
			H.ref_deltas = S.ref_deltas;
			H.mode_deltas = S.mode_deltas;
			H.seg = S.seg.clone();
		}
		self.tile_info(&Seq, &mut H, &mut R)?;
		H.base_q_idx = R.bits(8)? as u8;
		let Dq = |R: &mut BitReader| -> Result<i8> { Ok(if R.flag()? { su(R, 7)? as i8 } else { 0 }) };
		H.delta_q_y_dc = Dq(&mut R)?;
		if Seq.num_planes() > 1 {
			let DiffUv = if Seq.separate_uv_delta_q { R.flag()? } else { false };
			H.delta_q_u_dc = Dq(&mut R)?;
			H.delta_q_u_ac = Dq(&mut R)?;
			if DiffUv {
				H.delta_q_v_dc = Dq(&mut R)?;
				H.delta_q_v_ac = Dq(&mut R)?;
			} else {
				H.delta_q_v_dc = H.delta_q_u_dc;
				H.delta_q_v_ac = H.delta_q_u_ac;
			}
		}
		H.using_qmatrix = R.flag()?;
		if H.using_qmatrix {
			H.qm_y = R.bits(4)? as u8;
			H.qm_u = R.bits(4)? as u8;
			H.qm_v = if Seq.separate_uv_delta_q { R.bits(4)? as u8 } else { H.qm_u };
		}
		const BITS: [u32; 8] = [8, 6, 6, 6, 6, 3, 0, 0];
		const SIGNED: [bool; 8] = [true, true, true, true, true, false, false, false];
		const MAX: [i32; 8] = [255, 63, 63, 63, 63, 7, 0, 0];
		H.seg.enabled = R.flag()?;
		H.seg.update_map = false;
		H.seg.temporal_update = false;
		H.seg.update_data = false;
		if H.seg.enabled {
			if H.primary_ref_frame == 7u8 {
				H.seg.update_map = true;
				H.seg.update_data = true;
			} else {
				H.seg.update_map = R.flag()?;
				if H.seg.update_map {
					H.seg.temporal_update = R.flag()?;
				}
				H.seg.update_data = R.flag()?;
			}
			if H.seg.update_data {
				H.seg.feature_enabled = [[false; 8]; 8];
				H.seg.feature_data = [[0; 8]; 8];
				for I in 0..8 {
					for J in 0..8 {
						let En = R.flag()?;
						H.seg.feature_enabled[I][J] = En;
						if En {
							let Limit = MAX[J];
							let V = if SIGNED[J] { su(&mut R, 1 + BITS[J])?.clamp(-Limit, Limit) } else { (R.bits(BITS[J])? as i32).clamp(0, Limit) };
							H.seg.feature_data[I][J] = V as i16;
						}
					}
				}
			}
		} else {
			H.seg.feature_enabled = [[false; 8]; 8];
			H.seg.feature_data = [[0; 8]; 8];
		}
		if H.base_q_idx > 0 {
			H.delta_q_present = R.flag()?;
		}
		if H.delta_q_present {
			H.delta_q_res = R.bits(2)? as u8;
			if !H.allow_intrabc {
				H.delta_lf_present = R.flag()?;
			}
			if H.delta_lf_present {
				H.delta_lf_res = R.bits(2)? as u8;
				H.delta_lf_multi = R.flag()?;
			}
		}
		let mut AllLosslessSeg = true;
		for SegId in 0..8 {
			let Q = self.qidx(&H, SegId);
			let Lossless = Q == 0 && H.delta_q_y_dc == 0 && H.delta_q_u_ac == 0 && H.delta_q_u_dc == 0 && H.delta_q_v_ac == 0 && H.delta_q_v_dc == 0;
			AllLosslessSeg &= Lossless;
		}
		H.coded_lossless = AllLosslessSeg;
		let AllLossless = H.coded_lossless && H.frame_width == H.upscaled_width;
		if H.coded_lossless || H.allow_intrabc {
			H.loop_filter_level[0] = 0;
			H.loop_filter_level[1] = 0;
			H.ref_deltas = DEFAULT_REF_DELTAS;
			H.mode_deltas = [0; 2];
		} else {
			H.loop_filter_level[0] = R.bits(6)? as u8;
			H.loop_filter_level[1] = R.bits(6)? as u8;
			if Seq.num_planes() > 1 && (H.loop_filter_level[0] != 0 || H.loop_filter_level[1] != 0) {
				H.loop_filter_level[2] = R.bits(6)? as u8;
				H.loop_filter_level[3] = R.bits(6)? as u8;
			}
			H.sharpness = R.bits(3)? as u8;
			H.lf_delta_enabled = R.flag()?;
			if H.lf_delta_enabled {
				H.lf_delta_update = R.flag()?;
				if H.lf_delta_update {
					for I in 0..8 {
						if R.flag()? {
							H.ref_deltas[I] = su(&mut R, 7)? as i8;
						}
					}
					for I in 0..2 {
						if R.flag()? {
							H.mode_deltas[I] = su(&mut R, 7)? as i8;
						}
					}
				}
			}
		}
		if !(H.coded_lossless || H.allow_intrabc || !Seq.enable_cdef) {
			H.cdef_damping_minus_3 = R.bits(2)? as u8;
			H.cdef_bits = R.bits(2)? as u8;
			for I in 0..(1usize << H.cdef_bits) {
				H.cdef_y_pri[I] = R.bits(4)? as u8;
				H.cdef_y_sec[I] = R.bits(2)? as u8;
				if Seq.num_planes() > 1 {
					H.cdef_uv_pri[I] = R.bits(4)? as u8;
					H.cdef_uv_sec[I] = R.bits(2)? as u8;
				}
			}
		}
		if !(AllLossless || H.allow_intrabc || !Seq.enable_restoration) {
			const REMAP: [u8; 4] = [0, 3, 1, 2];
			let mut ChromaLr = false;
			for I in 0..Seq.num_planes() {
				H.lr_type[I] = REMAP[R.bits(2)? as usize];
				if H.lr_type[I] != 0 {
					H.uses_lr = true;
					if I > 0 {
						ChromaLr = true;
					}
				}
			}
			if H.uses_lr {
				if Seq.use_128x128_superblock {
					H.lr_unit_shift = R.bits(1)? as u8 + 1;
				} else {
					H.lr_unit_shift = R.bits(1)? as u8;
					if H.lr_unit_shift != 0 {
						H.lr_unit_shift += R.bits(1)? as u8;
					}
				}
				if Seq.subsampling_x && Seq.subsampling_y && ChromaLr {
					H.lr_uv_shift = R.bits(1)? as u8;
				}
			}
		}
		H.tx_mode = if H.coded_lossless { 0 } else if R.flag()? { 2 } else { 1 };
		H.reference_select = if H.frame_is_intra { false } else { R.flag()? };
		let mut SkipAllowed = false;
		if !(H.frame_is_intra || !H.reference_select || !Seq.enable_order_hint) {
			let (mut Fwd, mut Bwd) = (-1i32, -1i32);
			let (mut FwdHint, mut BwdHint) = (0u32, 0u32);
			for I in 0..7 {
				let Hint = self.slots[H.ref_frame_idx[I] as usize].order_hint;
				if self.rel_dist(Hint, H.order_hint) < 0 {
					if Fwd < 0 || self.rel_dist(Hint, FwdHint) > 0 {
						Fwd = I as i32;
						FwdHint = Hint;
					}
				} else if self.rel_dist(Hint, H.order_hint) > 0 && (Bwd < 0 || self.rel_dist(Hint, BwdHint) < 0) {
					Bwd = I as i32;
					BwdHint = Hint;
				}
			}
			if Fwd < 0 {
				SkipAllowed = false;
			} else if Bwd >= 0 {
				SkipAllowed = true;
			} else {
				let (mut Second, mut SecondHint) = (-1i32, 0u32);
				for I in 0..7 {
					let Hint = self.slots[H.ref_frame_idx[I] as usize].order_hint;
					if self.rel_dist(Hint, FwdHint) < 0 && (Second < 0 || self.rel_dist(Hint, SecondHint) > 0) {
						Second = I as i32;
						SecondHint = Hint;
					}
				}
				SkipAllowed = Second >= 0;
			}
		}
		H.skip_mode_present = if SkipAllowed { R.flag()? } else { false };
		H.allow_warped_motion = if H.frame_is_intra || H.error_resilient_mode || !Seq.enable_warped_motion { false } else { R.flag()? };
		H.reduced_tx_set = R.flag()?;
		if !H.frame_is_intra {
			for Rf in 1..8 {
				let Ty = if R.flag()? {
					if R.flag()? {
						2
					} else if R.flag()? {
						1
					} else {
						3
					}
				} else {
					0
				};
				H.gm_type[Rf] = Ty;
				if Ty >= 2 {
					self.read_global_param(&mut R, &mut H, &PrevGm, Rf, 2)?;
					self.read_global_param(&mut R, &mut H, &PrevGm, Rf, 3)?;
					if Ty == 3 {
						self.read_global_param(&mut R, &mut H, &PrevGm, Rf, 4)?;
						self.read_global_param(&mut R, &mut H, &PrevGm, Rf, 5)?;
					} else {
						H.gm_params[Rf][4] = -H.gm_params[Rf][3];
						H.gm_params[Rf][5] = H.gm_params[Rf][2];
					}
				}
				if Ty >= 1 {
					self.read_global_param(&mut R, &mut H, &PrevGm, Rf, 0)?;
					self.read_global_param(&mut R, &mut H, &PrevGm, Rf, 1)?;
				}
			}
		}
		self.film_grain(&Seq, &mut H, &mut R)?;
		H.header_bytes = R.position().div_ceil(8);
		Ok(H)

	}

	fn qidx(&self, H: &Header, SegId: usize) -> i32 {
		if H.seg.enabled && H.seg.feature_enabled[SegId][0] {
			(H.base_q_idx as i32 + H.seg.feature_data[SegId][0] as i32).clamp(0, 255)
		} else {
			H.base_q_idx as i32
		}
	}

	fn superres_params(&self, Seq: &Sequence, H: &mut Header, R: &mut BitReader) -> Result<()> {

		H.use_superres = if Seq.enable_superres { R.flag()? } else { false };
		H.superres_denom = if H.use_superres { R.bits(3)? + 9 } else { 8 };
		H.upscaled_width = H.frame_width;
		H.frame_width = (H.upscaled_width * 8 + H.superres_denom / 2) / H.superres_denom;
		Ok(())

	}

	fn compute_image_size(H: &mut Header) {

		H.mi_cols = 2 * H.frame_width.div_ceil(8);
		H.mi_rows = 2 * H.frame_height.div_ceil(8);

	}

	fn frame_size(&self, Seq: &Sequence, H: &mut Header, R: &mut BitReader) -> Result<()> {

		if H.frame_size_override_flag {
			H.frame_width = R.bits(Seq.frame_width_bits)? + 1;
			H.frame_height = R.bits(Seq.frame_height_bits)? + 1;
		} else {
			H.frame_width = Seq.max_frame_width;
			H.frame_height = Seq.max_frame_height;
		}
		self.superres_params(Seq, H, R)?;
		Self::compute_image_size(H);
		Ok(())

	}

	fn render_size(&self, H: &mut Header, R: &mut BitReader) -> Result<()> {

		if R.flag()? {
			H.render_width = R.bits(16)? + 1;
			H.render_height = R.bits(16)? + 1;
		} else {
			H.render_width = H.upscaled_width;
			H.render_height = H.frame_height;
		}
		Ok(())

	}

	fn set_frame_refs(&self, Seq: &Sequence, OrderHint: u32, Last: usize, Gold: usize) -> [u8; 7] {

		let mut Idx = [-1i32; 7];
		Idx[0] = Last as i32;
		Idx[3] = Gold as i32;
		let mut Used = [false; 8];
		Used[Last] = true;
		Used[Gold] = true;
		let Cur = 1i32 << (Seq.order_hint_bits - 1);
		let mut Shifted = [0i32; 8];
		for I in 0..8 {
			Shifted[I] = Cur + self.rel_dist(self.slots[I].order_hint, OrderHint);
		}
		let LastHint = Shifted[Last];
		let GoldHint = Shifted[Gold];
		let _ = (LastHint, GoldHint);
		let FindLatestBackward = |Used: &[bool; 8]| -> i32 {
			let (mut R, mut Latest) = (-1i32, 0i32);
			for I in 0..8 {
				let Hint = Shifted[I];
				if !Used[I] && Hint >= Cur && (R < 0 || Hint >= Latest) {
					R = I as i32;
					Latest = Hint;
				}
			}
			R
		};
		let FindEarliestBackward = |Used: &[bool; 8]| -> i32 {
			let (mut R, mut Earliest) = (-1i32, 0i32);
			for I in 0..8 {
				let Hint = Shifted[I];
				if !Used[I] && Hint >= Cur && (R < 0 || Hint < Earliest) {
					R = I as i32;
					Earliest = Hint;
				}
			}
			R
		};
		let FindLatestForward = |Used: &[bool; 8]| -> i32 {
			let (mut R, mut Latest) = (-1i32, 0i32);
			for I in 0..8 {
				let Hint = Shifted[I];
				if !Used[I] && Hint < Cur && (R < 0 || Hint >= Latest) {
					R = I as i32;
					Latest = Hint;
				}
			}
			R
		};
		let R = FindLatestBackward(&Used);
		if R >= 0 {
			Idx[6] = R;
			Used[R as usize] = true;
		}
		let R = FindEarliestBackward(&Used);
		if R >= 0 {
			Idx[4] = R;
			Used[R as usize] = true;
		}
		let R = FindEarliestBackward(&Used);
		if R >= 0 {
			Idx[5] = R;
			Used[R as usize] = true;
		}
		for &Refi in &[1usize, 2, 4, 5, 6] {
			if Idx[Refi] < 0 {
				let R = FindLatestForward(&Used);
				if R >= 0 {
					Idx[Refi] = R;
					Used[R as usize] = true;
				}
			}
		}
		let (mut R, mut Earliest) = (-1i32, 0i32);
		for I in 0..8 {
			let Hint = Shifted[I];
			if R < 0 || Hint < Earliest {
				R = I as i32;
				Earliest = Hint;
			}
		}
		let mut Out = [0u8; 7];
		for I in 0..7 {
			Out[I] = if Idx[I] < 0 { R as u8 } else { Idx[I] as u8 };
		}
		Out

	}

	fn tile_info(&self, Seq: &Sequence, H: &mut Header, R: &mut BitReader) -> Result<()> {

		let SbShift = if Seq.use_128x128_superblock { 5 } else { 4 };
		let SbCols = (H.mi_cols + (1 << SbShift) - 1) >> SbShift;
		let SbRows = (H.mi_rows + (1 << SbShift) - 1) >> SbShift;
		let SbSize = SbShift + 2;
		let MaxTileWidthSb = 4096 >> SbSize;
		let mut MaxTileAreaSb = (4096 * 2304) >> (2 * SbSize);
		let MinLog2TileCols = tile_log2(MaxTileWidthSb, SbCols);
		let MaxLog2TileCols = tile_log2(1, SbCols.min(64));
		let MaxLog2TileRows = tile_log2(1, SbRows.min(64));
		let MinLog2Tiles = MinLog2TileCols.max(tile_log2(MaxTileAreaSb, SbRows * SbCols));
		H.tile_widths_sb.clear();
		H.tile_heights_sb.clear();
		if R.flag()? {
			H.tile_cols_log2 = MinLog2TileCols;
			while H.tile_cols_log2 < MaxLog2TileCols {
				if R.flag()? {
					H.tile_cols_log2 += 1;
				} else {
					break;
				}
			}
			let Tw = (SbCols + (1 << H.tile_cols_log2) - 1) >> H.tile_cols_log2;
			let mut Start = 0;
			while Start < SbCols {
				H.tile_widths_sb.push(Tw.min(SbCols - Start));
				Start += Tw;
			}
			let MinLog2TileRows = MinLog2Tiles.saturating_sub(H.tile_cols_log2);
			H.tile_rows_log2 = MinLog2TileRows;
			while H.tile_rows_log2 < MaxLog2TileRows {
				if R.flag()? {
					H.tile_rows_log2 += 1;
				} else {
					break;
				}
			}
			let Th = (SbRows + (1 << H.tile_rows_log2) - 1) >> H.tile_rows_log2;
			let mut Start = 0;
			while Start < SbRows {
				H.tile_heights_sb.push(Th.min(SbRows - Start));
				Start += Th;
			}
		} else {
			let mut Widest = 0;
			let mut Start = 0;
			while Start < SbCols {
				let MaxW = (SbCols - Start).min(MaxTileWidthSb);
				let Size = ns(R, MaxW)? + 1;
				H.tile_widths_sb.push(Size);
				Widest = Widest.max(Size);
				Start += Size;
			}
			H.tile_cols_log2 = tile_log2(1, H.tile_widths_sb.len() as u32);
			MaxTileAreaSb = if MinLog2Tiles > 0 { (SbRows * SbCols) >> (MinLog2Tiles + 1) } else { SbRows * SbCols };
			let MaxTileHeightSb = (MaxTileAreaSb / Widest).max(1);
			let mut Start = 0;
			while Start < SbRows {
				let MaxH = (SbRows - Start).min(MaxTileHeightSb);
				let Size = ns(R, MaxH)? + 1;
				H.tile_heights_sb.push(Size);
				Start += Size;
			}
			H.tile_rows_log2 = tile_log2(1, H.tile_heights_sb.len() as u32);
		}
		H.tile_cols = H.tile_widths_sb.len() as u32;
		H.tile_rows = H.tile_heights_sb.len() as u32;
		if H.tile_cols > 64 || H.tile_rows > 64 {
			return Err(Error::Invalid("AV1 tile count"));
		}
		if H.tile_cols_log2 > 0 || H.tile_rows_log2 > 0 {
			H.context_update_tile_id = R.bits(H.tile_rows_log2 + H.tile_cols_log2)?;
			H.tile_size_bytes = R.bits(2)? + 1;
		}
		Ok(())

	}

	fn read_global_param(&self, R: &mut BitReader, H: &mut Header, Prev: &[[i32; 6]; 8], Rf: usize, Idx: usize) -> Result<()> {

		let mut AbsBits = 12;
		let mut PrecBits = 15;
		if Idx < 2 {
			if H.gm_type[Rf] == 1 {
				AbsBits = 9 - (!H.allow_high_precision_mv) as i32;
				PrecBits = 3 - (!H.allow_high_precision_mv) as i32;
			} else {
				AbsBits = 12;
				PrecBits = 6;
			}
		}
		let PrecDiff = 16i32 - PrecBits;
		let Round = if Idx % 3 == 2 { 1 << 16i32 } else { 0 };
		let Sub = if Idx % 3 == 2 { 1 << PrecBits } else { 0 };
		let Mx = 1 << AbsBits;
		let FwVal = (Prev[Rf][Idx] >> PrecDiff) - Sub;
		H.gm_params[Rf][Idx] = (decode_signed_subexp_with_ref(R, -Mx, Mx + 1, FwVal)? << PrecDiff) + Round;
		Ok(())

	}

	fn film_grain(&self, Seq: &Sequence, H: &mut Header, R: &mut BitReader) -> Result<()> {

		H.film_grain = FilmGrain::default();
		if !Seq.film_grain_params_present || (!H.show_frame && !H.showable_frame) {
			return Ok(());
		}
		let mut G = FilmGrain { apply_grain: R.flag()?, ..Default::default() };
		if !G.apply_grain {
			return Ok(());
		}
		G.grain_seed = R.bits(16)? as u16;
		let Update = if H.frame_type == INTER_FRAME { R.flag()? } else { true };
		if !Update {
			let Idx = R.bits(3)? as usize;
			let Seed = G.grain_seed;
			G = self.slots[Idx].film_grain.clone();
			G.grain_seed = Seed;
			G.apply_grain = true;
			H.film_grain = G;
			return Ok(());
		}
		let N = R.bits(4)?;
		for _ in 0..N {
			G.scaling_points_y.push((R.bits(8)? as u8, R.bits(8)? as u8));
		}
		G.chroma_scaling_from_luma = if Seq.mono_chrome { false } else { R.flag()? };
		if !(Seq.mono_chrome || G.chroma_scaling_from_luma || (Seq.subsampling_x && Seq.subsampling_y && N == 0)) {
			let N = R.bits(4)?;
			for _ in 0..N {
				G.scaling_points_cb.push((R.bits(8)? as u8, R.bits(8)? as u8));
			}
			let N = R.bits(4)?;
			for _ in 0..N {
				G.scaling_points_cr.push((R.bits(8)? as u8, R.bits(8)? as u8));
			}
		}
		G.grain_scaling_minus_8 = R.bits(2)? as u8;
		G.ar_coeff_lag = R.bits(2)? as u8;
		let NumPosLuma = 2 * G.ar_coeff_lag as usize * (G.ar_coeff_lag as usize + 1);
		let NumPosChroma;
		if !G.scaling_points_y.is_empty() {
			NumPosChroma = NumPosLuma + 1;
			for _ in 0..NumPosLuma {
				G.ar_coeffs_y_plus_128.push(R.bits(8)? as u8);
			}
		} else {
			NumPosChroma = NumPosLuma;
		}
		if G.chroma_scaling_from_luma || !G.scaling_points_cb.is_empty() {
			for _ in 0..NumPosChroma {
				G.ar_coeffs_cb_plus_128.push(R.bits(8)? as u8);
			}
		}
		if G.chroma_scaling_from_luma || !G.scaling_points_cr.is_empty() {
			for _ in 0..NumPosChroma {
				G.ar_coeffs_cr_plus_128.push(R.bits(8)? as u8);
			}
		}
		G.ar_coeff_shift_minus_6 = R.bits(2)? as u8;
		G.grain_scale_shift = R.bits(2)? as u8;
		if !G.scaling_points_cb.is_empty() {
			G.cb_mult = R.bits(8)? as u8;
			G.cb_luma_mult = R.bits(8)? as u8;
			G.cb_offset = R.bits(9)? as u16;
		}
		if !G.scaling_points_cr.is_empty() {
			G.cr_mult = R.bits(8)? as u8;
			G.cr_luma_mult = R.bits(8)? as u8;
			G.cr_offset = R.bits(9)? as u16;
		}
		G.overlap_flag = R.flag()?;
		G.clip_to_restricted_range = R.flag()?;
		H.film_grain = G;
		Ok(())

	}

	pub fn finish(&mut self, H: &Header) {

		let Some(Seq) = self.seq.as_ref() else { return };
		if H.show_existing_frame {
			if H.frame_type == KEY_FRAME {
				let S = self.slots[H.frame_to_show as usize].clone();
				for Slot in self.slots.iter_mut() {
					*Slot = S.clone();
				}
			}
			return;
		}
		let St = SlotState {
			valid: true,
			frame_id: self.current_frame_id,
			upscaled_width: H.upscaled_width,
			frame_width: H.frame_width,
			frame_height: H.frame_height,
			render_width: H.render_width,
			render_height: H.render_height,
			frame_type: H.frame_type,
			order_hint: H.order_hint,
			saved_order_hints: H.order_hints,
			gm_params: H.gm_params,
			ref_deltas: H.ref_deltas,
			mode_deltas: H.mode_deltas,
			seg: H.seg.clone(),
			film_grain: H.film_grain.clone(),
			showable: H.showable_frame,
			bit_depth: Seq.bit_depth,
		};
		for I in 0..8 {
			if H.refresh_frame_flags >> I & 1 != 0 {
				self.slots[I] = St.clone();
			}
		}

	}
}

#[derive(Debug, Clone, Copy)]
pub struct TileEntry {
	pub offset: usize,
	pub size: usize,
	pub row: u16,
	pub col: u16,
}

pub fn parse_tile_group(H: &Header, Body: &[u8]) -> Result<(u32, u32, usize, Vec<TileEntry>)> {

	let NumTiles = H.tile_cols * H.tile_rows;
	let mut R = BitReader::new(Body);
	let (mut Start, mut End) = (0, NumTiles - 1);
	if NumTiles > 1 && R.flag()? {
		let Bits = H.tile_cols_log2 + H.tile_rows_log2;
		Start = R.bits(Bits)?;
		End = R.bits(Bits)?;
	}
	if End >= NumTiles || Start > End {
		return Err(Error::Invalid("AV1 tile group range"));
	}
	let DataAt = R.position().div_ceil(8);
	let mut Pos = DataAt;
	let mut Tiles = Vec::new();
	for T in Start..=End {
		let Size;
		if T == End {
			Size = Body.len().checked_sub(Pos).ok_or(Error::Invalid("AV1 tile group cut short"))?;
		} else {
			let N = H.tile_size_bytes as usize;
			if Pos + N > Body.len() {
				return Err(Error::Invalid("AV1 tile size cut short"));
			}
			let mut V = 0usize;
			for K in 0..N {
				V |= (Body[Pos + K] as usize) << (8 * K);
			}
			Size = V + 1;
			Pos += N;
		}
		if Pos + Size > Body.len() {
			return Err(Error::Invalid("AV1 tile runs past the tile group"));
		}
		Tiles.push(TileEntry { offset: Pos - DataAt, size: Size, row: (T / H.tile_cols) as u16, col: (T % H.tile_cols) as u16 });
		Pos += Size;
	}
	Ok((Start, End, DataAt, Tiles))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn obu_split_with_sizes() {

		let D = [0x12, 0x00, 0x7a, 0x02, 0xaa, 0xbb];
		let O = split_obus(&D).unwrap();
		assert_eq!(O.len(), 2);
		assert_eq!(O[0].kind, OBU_TEMPORAL_DELIMITER);
		assert_eq!(O[1].kind, 15);
		assert_eq!(O[1].payload, &[0xaa, 0xbb]);

	}

	#[test]
	fn ns_reads_non_symmetric() {

		let D = [0b0111_0000];
		let mut R = BitReader::new(&D);
		assert_eq!(ns(&mut R, 5).unwrap(), 1);
		assert_eq!(ns(&mut R, 5).unwrap(), 3);

	}

	#[test]
	fn recenter() {

		assert_eq!(inverse_recenter(5, 11), 11);
		assert_eq!(inverse_recenter(5, 3), 3);
		assert_eq!(inverse_recenter(5, 4), 7);

	}
}
