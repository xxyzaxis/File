use crate::bits::BitReader;
use crate::{Error, Result, r};

pub mod nal_type {
	pub const BLA_W_LP: u8 = 16;
	pub const IDR_W_RADL: u8 = 19;
	pub const IDR_N_LP: u8 = 20;
	pub const CRA_NUT: u8 = 21;
	pub const RADL_N: u8 = 6;
	pub const RADL_R: u8 = 7;
	pub const RASL_N: u8 = 8;
	pub const RASL_R: u8 = 9;
	pub const EOS: u8 = 36;
	pub const EOB: u8 = 37;
	pub const RSV_IRAP_23: u8 = 23;
	pub const VPS: u8 = 32;
	pub const SPS: u8 = 33;
	pub const PPS: u8 = 34;
	pub const AUD: u8 = 35;
	pub const PREFIX_SEI: u8 = 39;
	pub const SUFFIX_SEI: u8 = 40;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NalHeader {
	pub nal_unit_type: u8,
	pub nuh_layer_id: u8,
	pub temporal_id: u8,
}

pub fn nal_header(B: &mut BitReader) -> Result<NalHeader> {

	let Forbidden = r!(B, u 1, "forbidden_zero_bit");
	if Forbidden != 0 {
		return Err(Error::Invalid("forbidden_zero_bit set"));
	}
	let NalUnitType = r!(B, u 6, "nal_unit_type") as u8;
	let NuhLayerId = r!(B, u 6, "nuh_layer_id") as u8;
	let t = r!(B, u 3, "nuh_temporal_id_plus1") as u8;
	if t == 0 {
		return Err(Error::Invalid("nuh_temporal_id_plus1 is 0"));
	}
	Ok(NalHeader { nal_unit_type: NalUnitType, nuh_layer_id: NuhLayerId, temporal_id: t - 1 })

}

pub fn nal_unit_type(Nal: &[u8]) -> Option<u8> {
	Nal.first().map(|B| (B >> 1) & 0x3f)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalingList {
	pub s4: [[u8; 16]; 6],
	pub s8: [[u8; 64]; 6],
	pub s16: [[u8; 64]; 6],
	pub s32: [[u8; 64]; 2],
	pub dc16: [u8; 6],
	pub dc32: [u8; 2],
}

const DEFAULT_INTRA: [u8; 64] = [
	16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20, 21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25,
	27, 30, 27, 25, 25, 29, 31, 35, 35, 31, 29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];
const DEFAULT_INTER: [u8; 64] = [
	16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20, 20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25,
	25, 25, 25, 25, 25, 28, 28, 28, 28, 28, 28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];

impl Default for ScalingList {
	fn default() -> Self {

		let Pick = |M: usize| if M < 3 { DEFAULT_INTRA } else { DEFAULT_INTER };
		Self {
			s4: [[16; 16]; 6],
			s8: std::array::from_fn(Pick),
			s16: std::array::from_fn(Pick),
			s32: [DEFAULT_INTRA, DEFAULT_INTER],
			dc16: [16; 6],
			dc32: [16; 2],
		}

	}
}

impl ScalingList {
	fn list(&self, SizeId: usize, M: usize) -> Vec<u8> {
		match SizeId {
			0 => self.s4[M].to_vec(),
			1 => self.s8[M].to_vec(),
			2 => self.s16[M].to_vec(),
			_ => self.s32[M / 3].to_vec(),
		}
	}

	fn set(&mut self, SizeId: usize, M: usize, V: &[u8], Dc: u8) {
		match SizeId {
			0 => self.s4[M].copy_from_slice(&V[..16]),
			1 => self.s8[M].copy_from_slice(&V[..64]),
			2 => {
				self.s16[M].copy_from_slice(&V[..64]);
				self.dc16[M] = Dc;
			}
			_ => {
				self.s32[M / 3].copy_from_slice(&V[..64]);
				self.dc32[M / 3] = Dc;
			}
		}
	}

	fn dc(&self, SizeId: usize, M: usize) -> u8 {
		match SizeId {
			2 => self.dc16[M],
			3 => self.dc32[M / 3],
			_ => 16,
		}
	}

	fn read(B: &mut BitReader) -> Result<Self> {

		let mut Sl = ScalingList::default();
		for SizeId in 0..4usize {
			let Step = if SizeId == 3 { 3 } else { 1 };
			let mut M = 0usize;
			while M < 6 {
				let Coded = r!(B, flag, "scaling_list_pred_mode_flag[{}][{}]", SizeId, M);
				if !Coded {
					let Delta = r!(B, ue, "scaling_list_pred_matrix_id_delta[{}][{}]", SizeId, M) as usize;
					if Delta == 0 {
						let D = ScalingList::default();
						Sl.set(SizeId, M, &D.list(SizeId, M), 16);
					} else {
						let Rm = M.checked_sub(Delta * Step).ok_or(Error::Invalid("scaling list reference"))?;
						let (V, Dc) = (Sl.list(SizeId, Rm), Sl.dc(SizeId, Rm));
						Sl.set(SizeId, M, &V, Dc);
					}
				} else {
					let N = (1usize << (4 + (SizeId << 1))).min(64);
					let mut Next = 8i32;
					let mut Dc = 16u8;
					if SizeId > 1 {
						let D = r!(B, se, "scaling_list_dc_coef_minus8[{}][{}]", SizeId - 2, M);
						if !(-7..=247).contains(&D) {
							return Err(Error::Invalid("scaling_list_dc_coef_minus8"));
						}
						Next = D + 8;
						Dc = Next as u8;
					}
					let mut V = vec![0u8; N];
					for (I, X) in V.iter_mut().enumerate() {
						let Delta = r!(B, se, "scaling_list_delta_coeff[{}][{}][{}]", SizeId, M, I);
						if !(-128..=127).contains(&Delta) {
							return Err(Error::Invalid("scaling_list_delta_coef"));
						}
						Next = (Next + Delta + 256).rem_euclid(256);
						*X = Next as u8;
					}
					Sl.set(SizeId, M, &V, Dc);
				}
				M += Step;
			}
		}
		Ok(Sl)

	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StRps {
	pub delta_poc_s0: Vec<i32>,
	pub used_s0: Vec<bool>,
	pub delta_poc_s1: Vec<i32>,
	pub used_s1: Vec<bool>,
}

impl StRps {
	pub fn num_negative(&self) -> usize {
		self.delta_poc_s0.len()
	}
	pub fn num_positive(&self) -> usize {
		self.delta_poc_s1.len()
	}
	pub fn num_delta_pocs(&self) -> usize {
		self.num_negative() + self.num_positive()
	}

	pub fn read(B: &mut BitReader, Idx: usize, NumSets: usize, Sets: &[StRps]) -> Result<Self> {
		Ok(Self::read_with_ref(B, Idx, NumSets, Sets)?.0)
	}

	pub fn read_with_ref(B: &mut BitReader, Idx: usize, NumSets: usize, Sets: &[StRps]) -> Result<(Self, usize)> {

		let Predicted = Idx != 0 && r!(B, flag, "inter_ref_pic_set_prediction_flag");
		if Predicted {
			let DeltaIdx = if Idx == NumSets { r!(B, ue, "delta_idx_minus1") as usize + 1 } else { 1 };
			let RefIdx = Idx.checked_sub(DeltaIdx).ok_or(Error::Invalid("delta_idx_minus1"))?;
			let Rs = Sets.get(RefIdx).ok_or(Error::Invalid("reference RPS"))?;
			let Sign = r!(B, flag, "delta_rps_sign");
			let Abs = r!(B, ue, "abs_delta_rps_minus1") as i32 + 1;
			if Abs > 1 << 15 {
				return Err(Error::Invalid("abs_delta_rps_minus1"));
			}
			let DeltaRps = if Sign { -Abs } else { Abs };
			let N = Rs.num_delta_pocs();
			let mut Used = vec![false; N + 1];
			let mut UseDelta = vec![true; N + 1];
			for J in 0..=N {
				Used[J] = r!(B, flag, "used_by_curr_pic_flag[{}]", J);
				if !Used[J] {
					UseDelta[J] = r!(B, flag, "use_delta_flag[{}]", J);
				}
			}
			let Nn = Rs.num_negative();
			let Np = Rs.num_positive();
			let mut Out = StRps::default();
			for J in (0..Np).rev() {
				let D = Rs.delta_poc_s1[J] + DeltaRps;
				if D < 0 && UseDelta[Nn + J] {
					Out.delta_poc_s0.push(D);
					Out.used_s0.push(Used[Nn + J]);
				}
			}
			if DeltaRps < 0 && UseDelta[N] {
				Out.delta_poc_s0.push(DeltaRps);
				Out.used_s0.push(Used[N]);
			}
			for J in 0..Nn {
				let D = Rs.delta_poc_s0[J] + DeltaRps;
				if D < 0 && UseDelta[J] {
					Out.delta_poc_s0.push(D);
					Out.used_s0.push(Used[J]);
				}
			}
			for J in (0..Nn).rev() {
				let D = Rs.delta_poc_s0[J] + DeltaRps;
				if D > 0 && UseDelta[J] {
					Out.delta_poc_s1.push(D);
					Out.used_s1.push(Used[J]);
				}
			}
			if DeltaRps > 0 && UseDelta[N] {
				Out.delta_poc_s1.push(DeltaRps);
				Out.used_s1.push(Used[N]);
			}
			for J in 0..Np {
				let D = Rs.delta_poc_s1[J] + DeltaRps;
				if D > 0 && UseDelta[Nn + J] {
					Out.delta_poc_s1.push(D);
					Out.used_s1.push(Used[Nn + J]);
				}
			}
			if Out.num_delta_pocs() > 16 {
				return Err(Error::Invalid("too many reference pictures"));
			}
			Ok((Out, N))
		} else {
			let Nn = r!(B, ue, "num_negative_pics") as usize;
			let Np = r!(B, ue, "num_positive_pics") as usize;
			if Nn > 16 || Np > 16 || Nn + Np > 16 {
				return Err(Error::Invalid("too many reference pictures"));
			}
			let mut Out = StRps::default();
			let mut Poc = 0i32;
			for I in 0..Nn {
				let D = r!(B, ue, "delta_poc_s0_minus1[{}]", I) as i32 + 1;
				Poc -= D;
				Out.delta_poc_s0.push(Poc);
				Out.used_s0.push(r!(B, flag, "used_by_curr_pic_s0_flag[{}]", I));
			}
			Poc = 0;
			for I in 0..Np {
				let D = r!(B, ue, "delta_poc_s1_minus1[{}]", I) as i32 + 1;
				Poc += D;
				Out.delta_poc_s1.push(Poc);
				Out.used_s1.push(r!(B, flag, "used_by_curr_pic_s1_flag[{}]", I));
			}
			Ok((Out, 0))
		}

	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
	pub profile_idc: u8,
	pub tier: bool,
	pub level_idc: u8,
	pub compatibility: u32,
}

fn profile_tier_level(B: &mut BitReader, MaxSubLayersMinus1: u8) -> Result<Profile> {

	let _space = r!(B, u 2, "general_profile_space");
	let Tier = r!(B, flag, "general_tier_flag");
	let ProfileIdc = r!(B, u 5, "general_profile_idc") as u8;
	let mut Compatibility = 0u32;
	for J in 0..32 {
		if r!(B, flag, "general_profile_compatibility_flag[{}]", J) {
			Compatibility |= 1 << J;
		}
	}
	r!(B, flag, "general_progressive_source_flag");
	r!(B, flag, "general_interlaced_source_flag");
	r!(B, flag, "general_non_packed_constraint_flag");
	r!(B, flag, "general_frame_only_constraint_flag");
	B.skip(44)?;
	let LevelIdc = r!(B, u 8, "general_level_idc") as u8;
	let N = MaxSubLayersMinus1 as usize;
	let mut ProfilePresent = [false; 8];
	let mut LevelPresent = [false; 8];
	for I in 0..N {
		ProfilePresent[I] = r!(B, flag, "sub_layer_profile_present_flag[{}]", I);
		LevelPresent[I] = r!(B, flag, "sub_layer_level_present_flag[{}]", I);
	}
	if N > 0 {
		B.skip(2 * (8 - N))?;
	}
	for I in 0..N {
		if ProfilePresent[I] {
			B.skip(88)?;
		}
		if LevelPresent[I] {
			B.skip(8)?;
		}
	}
	Ok(Profile { profile_idc: ProfileIdc, tier: Tier, level_idc: LevelIdc, compatibility: Compatibility })

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vps {
	pub id: u8,
}

pub fn vps(B: &mut BitReader) -> Result<Vps> {

	let Id = r!(B, u 4, "vps_video_parameter_set_id") as u8;
	Ok(Vps { id: Id })

}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vui {
	pub sar: (u16, u16),
	pub full_range: bool,
	pub colour_primaries: u8,
	pub transfer_characteristics: u8,
	pub matrix_coefficients: u8,
	pub timing: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sps {
	pub id: u8,
	pub vps_id: u8,
	pub max_sub_layers_minus1: u8,
	pub profile: Profile,
	pub chroma_format_idc: u8,
	pub separate_colour_plane: bool,
	pub width: u32,
	pub height: u32,
	pub crop: (u32, u32, u32, u32),
	pub bit_depth_luma: u8,
	pub bit_depth_chroma: u8,
	pub log2_max_poc_lsb: u8,
	pub max_dec_pic_buffering_minus1: u8,
	pub max_num_reorder_pics: u8,
	pub max_latency_increase_plus1: u32,
	pub log2_min_cb_size: u8,
	pub log2_diff_max_min_cb_size: u8,
	pub log2_min_tb_size: u8,
	pub log2_diff_max_min_tb_size: u8,
	pub max_transform_hierarchy_depth_inter: u8,
	pub max_transform_hierarchy_depth_intra: u8,
	pub scaling_list_enabled: bool,
	pub scaling_list: Option<ScalingList>,
	pub amp_enabled: bool,
	pub sao_enabled: bool,
	pub pcm: Option<Pcm>,
	pub st_rps: Vec<StRps>,
	pub long_term_refs_present: bool,
	pub lt_ref_pics: Vec<(u32, bool)>,
	pub temporal_mvp_enabled: bool,
	pub strong_intra_smoothing: bool,
	pub vui: Vui,
	pub range_extension: RangeExtension,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
	pub bit_depth_luma: u8,
	pub bit_depth_chroma: u8,
	pub log2_min_size: u8,
	pub log2_diff_max_min_size: u8,
	pub loop_filter_disabled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RangeExtension {
	pub transform_skip_rotation: bool,
	pub transform_skip_context: bool,
	pub implicit_rdpcm: bool,
	pub explicit_rdpcm: bool,
	pub extended_precision_processing: bool,
	pub intra_smoothing_disabled: bool,
	pub high_precision_offsets: bool,
	pub persistent_rice_adaptation: bool,
	pub cabac_bypass_alignment: bool,
}

impl Sps {
	pub fn display_size(&self) -> (u32, u32) {

		let (L, R, t, B) = self.crop;
		(self.width.saturating_sub(L + R), self.height.saturating_sub(t + B))

	}
	pub fn log2_ctb_size(&self) -> u8 {
		self.log2_min_cb_size + self.log2_diff_max_min_cb_size
	}
}

fn hrd_parameters(B: &mut BitReader, Common: bool, MaxSubLayersMinus1: u8) -> Result<()> {

	let (mut Nal, mut Vcl, mut SubPic) = (false, false, false);
	if Common {
		Nal = r!(B, flag, "nal_hrd_parameters_present_flag");
		Vcl = r!(B, flag, "vcl_hrd_parameters_present_flag");
		if Nal || Vcl {
			SubPic = r!(B, flag, "sub_pic_hrd_params_present_flag");
			if SubPic {
				r!(B, u 8, "tick_divisor_minus2");
				r!(B, u 5, "du_cpb_removal_delay_increment_length_minus1");
				r!(B, flag, "sub_pic_cpb_params_in_pic_timing_sei_flag");
				r!(B, u 5, "dpb_output_delay_du_length_minus1");
			}
			r!(B, u 4, "bit_rate_scale");
			r!(B, u 4, "cpb_size_scale");
			if SubPic {
				r!(B, u 4, "cpb_size_du_scale");
			}
			r!(B, u 5, "initial_cpb_removal_delay_length_minus1");
			r!(B, u 5, "au_cpb_removal_delay_length_minus1");
			r!(B, u 5, "dpb_output_delay_length_minus1");
		}
	}
	for I in 0..=MaxSubLayersMinus1 as usize {
		let General = r!(B, flag, "fixed_pic_rate_general_flag[{}]", I);
		let Within = if !General { r!(B, flag, "fixed_pic_rate_within_cvs_flag[{}]", I) } else { true };
		let mut LowDelay = false;
		if Within {
			r!(B, ue, "elemental_duration_in_tc_minus1[{}]", I);
		} else {
			LowDelay = r!(B, flag, "low_delay_hrd_flag[{}]", I);
		}
		let CpbCnt = if !LowDelay { r!(B, ue, "cpb_cnt_minus1[{}]", I) as usize } else { 0 };
		if CpbCnt > 31 {
			return Err(Error::Invalid("cpb_cnt_minus1"));
		}
		for Present in [Nal, Vcl] {
			if Present {
				for J in 0..=CpbCnt {
					r!(B, ue, "bit_rate_value_minus1[{}]", J);
					r!(B, ue, "cpb_size_value_minus1[{}]", J);
					if SubPic {
						r!(B, ue, "cpb_size_du_value_minus1[{}]", J);
						r!(B, ue, "bit_rate_du_value_minus1[{}]", J);
					}
					r!(B, flag, "cbr_flag[{}]", J);
				}
			}
		}
	}
	Ok(())

}

fn vui(B: &mut BitReader, MaxSubLayersMinus1: u8) -> Result<Vui> {

	let mut V = Vui { sar: (1, 1), colour_primaries: 2, transfer_characteristics: 2, matrix_coefficients: 2, ..Default::default() };
	if r!(B, flag, "aspect_ratio_info_present_flag") {
		let Idc = r!(B, u 8, "aspect_ratio_idc");
		const SAR: [(u16, u16); 17] =
			[(0, 0), (1, 1), (12, 11), (10, 11), (16, 11), (40, 33), (24, 11), (20, 11), (32, 11), (80, 33), (18, 11), (15, 11), (64, 33), (160, 99), (4, 3), (3, 2), (2, 1)];
		if Idc == 255 {
			let W = r!(B, u 16, "sar_width") as u16;
			let h = r!(B, u 16, "sar_height") as u16;
			V.sar = (W, h);
		} else if let Some(&S) = SAR.get(Idc as usize) {
			V.sar = S;
		}
	}
	if r!(B, flag, "overscan_info_present_flag") {
		r!(B, flag, "overscan_appropriate_flag");
	}
	if r!(B, flag, "video_signal_type_present_flag") {
		r!(B, u 3, "video_format");
		V.full_range = r!(B, flag, "video_full_range_flag");
		if r!(B, flag, "colour_description_present_flag") {
			V.colour_primaries = r!(B, u 8, "colour_primaries") as u8;
			V.transfer_characteristics = r!(B, u 8, "transfer_characteristics") as u8;
			V.matrix_coefficients = r!(B, u 8, "matrix_coefficients") as u8;
		}
	}
	if r!(B, flag, "chroma_loc_info_present_flag") {
		r!(B, ue, "chroma_sample_loc_type_top_field");
		r!(B, ue, "chroma_sample_loc_type_bottom_field");
	}
	r!(B, flag, "neutral_chroma_indication_flag");
	r!(B, flag, "field_seq_flag");
	r!(B, flag, "frame_field_info_present_flag");
	if r!(B, flag, "default_display_window_flag") {
		r!(B, ue, "def_disp_win_left_offset");
		r!(B, ue, "def_disp_win_right_offset");
		r!(B, ue, "def_disp_win_top_offset");
		r!(B, ue, "def_disp_win_bottom_offset");
	}
	if r!(B, flag, "vui_timing_info_present_flag") {
		let N = r!(B, u 32, "vui_num_units_in_tick");
		let t = r!(B, u 32, "vui_time_scale");
		V.timing = Some((N, t));
		if r!(B, flag, "vui_poc_proportional_to_timing_flag") {
			r!(B, ue, "vui_num_ticks_poc_diff_one_minus1");
		}
		if r!(B, flag, "vui_hrd_parameters_present_flag") {
			hrd_parameters(B, true, MaxSubLayersMinus1)?;
		}
	}
	if r!(B, flag, "bitstream_restriction_flag") {
		r!(B, flag, "tiles_fixed_structure_flag");
		r!(B, flag, "motion_vectors_over_pic_boundaries_flag");
		r!(B, flag, "restricted_ref_pic_lists_flag");
		r!(B, ue, "min_spatial_segmentation_idc");
		r!(B, ue, "max_bytes_per_pic_denom");
		r!(B, ue, "max_bits_per_min_cu_denom");
		r!(B, ue, "log2_max_mv_length_horizontal");
		r!(B, ue, "log2_max_mv_length_vertical");
	}
	Ok(V)

}

pub fn sps(B: &mut BitReader) -> Result<Sps> {

	let VpsId = r!(B, u 4, "sps_video_parameter_set_id") as u8;
	let MaxSubLayersMinus1 = r!(B, u 3, "sps_max_sub_layers_minus1") as u8;
	if MaxSubLayersMinus1 > 6 {
		return Err(Error::Invalid("sps_max_sub_layers_minus1"));
	}
	r!(B, flag, "sps_temporal_id_nesting_flag");
	let Profile = profile_tier_level(B, MaxSubLayersMinus1)?;
	let Id = r!(B, ue, "sps_seq_parameter_set_id");
	if Id > 15 {
		return Err(Error::Invalid("sps_seq_parameter_set_id"));
	}
	let ChromaFormatIdc = r!(B, ue, "chroma_format_idc");
	if ChromaFormatIdc > 3 {
		return Err(Error::Invalid("chroma_format_idc"));
	}
	let SeparateColourPlane = ChromaFormatIdc == 3 && r!(B, flag, "separate_colour_plane_flag");
	let Width = r!(B, ue, "pic_width_in_luma_samples");
	let Height = r!(B, ue, "pic_height_in_luma_samples");
	if Width == 0 || Height == 0 || Width > 16888 || Height > 16888 {
		return Err(Error::Invalid("picture size"));
	}
	let mut Crop = (0, 0, 0, 0);
	if r!(B, flag, "conformance_window_flag") {
		let (Sx, Sy) = match ChromaFormatIdc {
			1 => (2, 2),
			2 => (2, 1),
			_ => (1, 1),
		};
		Crop.0 = r!(B, ue, "conf_win_left_offset") * Sx;
		Crop.1 = r!(B, ue, "conf_win_right_offset") * Sx;
		Crop.2 = r!(B, ue, "conf_win_top_offset") * Sy;
		Crop.3 = r!(B, ue, "conf_win_bottom_offset") * Sy;
	}
	let BitDepthLuma = r!(B, ue, "bit_depth_luma_minus8") + 8;
	let BitDepthChroma = r!(B, ue, "bit_depth_chroma_minus8") + 8;
	if BitDepthLuma > 16 || BitDepthChroma > 16 {
		return Err(Error::Invalid("bit depth"));
	}
	let Log2MaxPocLsb = r!(B, ue, "log2_max_pic_order_cnt_lsb_minus4") + 4;
	if Log2MaxPocLsb > 16 {
		return Err(Error::Invalid("log2_max_pic_order_cnt_lsb_minus4"));
	}
	let Ordering = r!(B, flag, "sps_sub_layer_ordering_info_present_flag");
	let (mut Dpb, mut Reorder, mut Latency) = (0, 0, 0);
	let First = if Ordering { 0 } else { MaxSubLayersMinus1 as usize };
	for I in First..=MaxSubLayersMinus1 as usize {
		Dpb = r!(B, ue, "sps_max_dec_pic_buffering_minus1[{}]", I);
		Reorder = r!(B, ue, "sps_max_num_reorder_pics[{}]", I);
		Latency = r!(B, ue, "sps_max_latency_increase_plus1[{}]", I);
	}
	if Dpb > 15 || Reorder > Dpb {
		return Err(Error::Invalid("decoded picture buffer size"));
	}
	let Log2MinCbSize = r!(B, ue, "log2_min_luma_coding_block_size_minus3") + 3;
	let Log2DiffMaxMinCbSize = r!(B, ue, "log2_diff_max_min_luma_coding_block_size");
	let Log2MinTbSize = r!(B, ue, "log2_min_luma_transform_block_size_minus2") + 2;
	let Log2DiffMaxMinTbSize = r!(B, ue, "log2_diff_max_min_luma_transform_block_size");
	if Log2MinCbSize + Log2DiffMaxMinCbSize > 6 || Log2MinTbSize + Log2DiffMaxMinTbSize > 5 {
		return Err(Error::Invalid("block sizes"));
	}
	let MaxTransformHierarchyDepthInter = r!(B, ue, "max_transform_hierarchy_depth_inter") as u8;
	let MaxTransformHierarchyDepthIntra = r!(B, ue, "max_transform_hierarchy_depth_intra") as u8;
	let ScalingListEnabled = r!(B, flag, "scaling_list_enabled_flag");
	let mut ScalingList = None;
	if ScalingListEnabled && r!(B, flag, "sps_scaling_list_data_present_flag") {
		ScalingList = Some(ScalingList::read(B)?);
	}
	let AmpEnabled = r!(B, flag, "amp_enabled_flag");
	let SaoEnabled = r!(B, flag, "sample_adaptive_offset_enabled_flag");
	let mut Pcm = None;
	if r!(B, flag, "pcm_enabled_flag") {
		Pcm = Some(Pcm {
			bit_depth_luma: r!(B, u 4, "pcm_sample_bit_depth_luma_minus1") as u8 + 1,
			bit_depth_chroma: r!(B, u 4, "pcm_sample_bit_depth_chroma_minus1") as u8 + 1,
			log2_min_size: r!(B, ue, "log2_min_pcm_luma_coding_block_size_minus3") as u8 + 3,
			log2_diff_max_min_size: r!(B, ue, "log2_diff_max_min_pcm_luma_coding_block_size") as u8,
			loop_filter_disabled: r!(B, flag, "pcm_loop_filter_disabled_flag"),
		});
	}
	let N = r!(B, ue, "num_short_term_ref_pic_sets") as usize;
	if N > 64 {
		return Err(Error::Invalid("num_short_term_ref_pic_sets"));
	}
	let mut StRps = Vec::with_capacity(N);
	for I in 0..N {
		let S = StRps::read(B, I, N, &StRps)?;
		StRps.push(S);
	}
	let LongTermRefsPresent = r!(B, flag, "long_term_ref_pics_present_flag");
	let mut LtRefPics = Vec::new();
	if LongTermRefsPresent {
		let N = r!(B, ue, "num_long_term_ref_pics_sps") as usize;
		if N > 32 {
			return Err(Error::Invalid("num_long_term_ref_pics_sps"));
		}
		for I in 0..N {
			let Lsb = r!(B, u Log2MaxPocLsb, "lt_ref_pic_poc_lsb_sps[{}]", I);
			let Used = r!(B, flag, "used_by_curr_pic_lt_sps_flag[{}]", I);
			LtRefPics.push((Lsb, Used));
		}
	}
	let TemporalMvpEnabled = r!(B, flag, "sps_temporal_mvp_enabled_flag");
	let StrongIntraSmoothing = r!(B, flag, "strong_intra_smoothing_enabled_flag");
	let vui = if r!(B, flag, "vui_parameters_present_flag") {
		vui(B, MaxSubLayersMinus1)?
	} else {
		Vui { sar: (1, 1), colour_primaries: 2, transfer_characteristics: 2, matrix_coefficients: 2, ..Default::default() }
	};
	let mut RangeExtension = RangeExtension::default();
	if r!(B, flag, "sps_extension_present_flag") {
		let Range = r!(B, flag, "sps_range_extension_flag");
		r!(B, flag, "sps_multilayer_extension_flag");
		r!(B, flag, "sps_3d_extension_flag");
		r!(B, flag, "sps_scc_extension_flag");
		r!(B, u 4, "sps_extension_4bits");
		if Range {
			RangeExtension = RangeExtension {
				transform_skip_rotation: r!(B, flag, "transform_skip_rotation_enabled_flag"),
				transform_skip_context: r!(B, flag, "transform_skip_context_enabled_flag"),
				implicit_rdpcm: r!(B, flag, "implicit_rdpcm_enabled_flag"),
				explicit_rdpcm: r!(B, flag, "explicit_rdpcm_enabled_flag"),
				extended_precision_processing: r!(B, flag, "extended_precision_processing_flag"),
				intra_smoothing_disabled: r!(B, flag, "intra_smoothing_disabled_flag"),
				high_precision_offsets: r!(B, flag, "high_precision_offsets_enabled_flag"),
				persistent_rice_adaptation: r!(B, flag, "persistent_rice_adaptation_enabled_flag"),
				cabac_bypass_alignment: r!(B, flag, "cabac_bypass_alignment_enabled_flag"),
			};
		}
	}
	Ok(Sps {
		id: Id as u8,
		vps_id: VpsId,
		max_sub_layers_minus1: MaxSubLayersMinus1,
		profile: Profile,
		chroma_format_idc: ChromaFormatIdc as u8,
		separate_colour_plane: SeparateColourPlane,
		width: Width,
		height: Height,
		crop: Crop,
		bit_depth_luma: BitDepthLuma as u8,
		bit_depth_chroma: BitDepthChroma as u8,
		log2_max_poc_lsb: Log2MaxPocLsb as u8,
		max_dec_pic_buffering_minus1: Dpb as u8,
		max_num_reorder_pics: Reorder as u8,
		max_latency_increase_plus1: Latency,
		log2_min_cb_size: Log2MinCbSize as u8,
		log2_diff_max_min_cb_size: Log2DiffMaxMinCbSize as u8,
		log2_min_tb_size: Log2MinTbSize as u8,
		log2_diff_max_min_tb_size: Log2DiffMaxMinTbSize as u8,
		max_transform_hierarchy_depth_inter: MaxTransformHierarchyDepthInter,
		max_transform_hierarchy_depth_intra: MaxTransformHierarchyDepthIntra,
		scaling_list_enabled: ScalingListEnabled,
		scaling_list: ScalingList,
		amp_enabled: AmpEnabled,
		sao_enabled: SaoEnabled,
		pcm: Pcm,
		st_rps: StRps,
		long_term_refs_present: LongTermRefsPresent,
		lt_ref_pics: LtRefPics,
		temporal_mvp_enabled: TemporalMvpEnabled,
		strong_intra_smoothing: StrongIntraSmoothing,
		vui,
		range_extension: RangeExtension,
	})

}

#[derive(Debug, Clone, PartialEq)]
pub struct Pps {
	pub id: u8,
	pub sps_id: u8,
	pub dependent_slice_segments_enabled: bool,
	pub output_flag_present: bool,
	pub num_extra_slice_header_bits: u8,
	pub sign_data_hiding_enabled: bool,
	pub cabac_init_present: bool,
	pub num_ref_idx_l0_default_active_minus1: u8,
	pub num_ref_idx_l1_default_active_minus1: u8,
	pub init_qp_minus26: i8,
	pub constrained_intra_pred: bool,
	pub transform_skip_enabled: bool,
	pub cu_qp_delta_enabled: bool,
	pub diff_cu_qp_delta_depth: u8,
	pub cb_qp_offset: i8,
	pub cr_qp_offset: i8,
	pub slice_chroma_qp_offsets_present: bool,
	pub weighted_pred: bool,
	pub weighted_bipred: bool,
	pub transquant_bypass_enabled: bool,
	pub tiles_enabled: bool,
	pub entropy_coding_sync_enabled: bool,
	pub tiles: Option<Tiles>,
	pub loop_filter_across_slices: bool,
	pub deblocking_filter_control_present: bool,
	pub deblocking_filter_override_enabled: bool,
	pub deblocking_filter_disabled: bool,
	pub beta_offset_div2: i8,
	pub tc_offset_div2: i8,
	pub scaling_list: Option<ScalingList>,
	pub lists_modification_present: bool,
	pub log2_parallel_merge_level: u8,
	pub slice_segment_header_extension_present: bool,
	pub range_extension: Option<PpsRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tiles {
	pub columns: u16,
	pub rows: u16,
	pub uniform_spacing: bool,
	pub column_widths: Vec<u16>,
	pub row_heights: Vec<u16>,
	pub loop_filter_across_tiles: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PpsRange {
	pub log2_max_transform_skip_block_size: u8,
	pub cross_component_prediction: bool,
	pub chroma_qp_offset_list_enabled: bool,
	pub diff_cu_chroma_qp_offset_depth: u8,
	pub cb_qp_offset_list: Vec<i8>,
	pub cr_qp_offset_list: Vec<i8>,
	pub log2_sao_offset_scale_luma: u8,
	pub log2_sao_offset_scale_chroma: u8,
}

pub fn pps(B: &mut BitReader) -> Result<Pps> {

	let Id = r!(B, ue, "pps_pic_parameter_set_id");
	let SpsId = r!(B, ue, "pps_seq_parameter_set_id");
	if Id > 63 || SpsId > 15 {
		return Err(Error::Invalid("parameter set id"));
	}
	let DependentSliceSegmentsEnabled = r!(B, flag, "dependent_slice_segments_enabled_flag");
	let OutputFlagPresent = r!(B, flag, "output_flag_present_flag");
	let NumExtraSliceHeaderBits = r!(B, u 3, "num_extra_slice_header_bits") as u8;
	let SignDataHidingEnabled = r!(B, flag, "sign_data_hiding_enabled_flag");
	let CabacInitPresent = r!(B, flag, "cabac_init_present_flag");
	let L0 = r!(B, ue, "num_ref_idx_l0_default_active_minus1");
	let L1 = r!(B, ue, "num_ref_idx_l1_default_active_minus1");
	if L0 > 14 || L1 > 14 {
		return Err(Error::Invalid("num_ref_idx_default_active_minus1"));
	}
	let InitQpMinus26 = r!(B, se, "init_qp_minus26");
	if !(-(26 + 6 * 8)..=25).contains(&InitQpMinus26) {
		return Err(Error::Invalid("init_qp_minus26"));
	}
	let ConstrainedIntraPred = r!(B, flag, "constrained_intra_pred_flag");
	let TransformSkipEnabled = r!(B, flag, "transform_skip_enabled_flag");
	let CuQpDeltaEnabled = r!(B, flag, "cu_qp_delta_enabled_flag");
	let DiffCuQpDeltaDepth = if CuQpDeltaEnabled { r!(B, ue, "diff_cu_qp_delta_depth") as u8 } else { 0 };
	let CbQpOffset = r!(B, se, "pps_cb_qp_offset");
	let CrQpOffset = r!(B, se, "pps_cr_qp_offset");
	if !(-12..=12).contains(&CbQpOffset) || !(-12..=12).contains(&CrQpOffset) {
		return Err(Error::Invalid("chroma QP offset"));
	}
	let SliceChromaQpOffsetsPresent = r!(B, flag, "pps_slice_chroma_qp_offsets_present_flag");
	let WeightedPred = r!(B, flag, "weighted_pred_flag");
	let WeightedBipred = r!(B, flag, "weighted_bipred_flag");
	let TransquantBypassEnabled = r!(B, flag, "transquant_bypass_enabled_flag");
	let TilesEnabled = r!(B, flag, "tiles_enabled_flag");
	let EntropyCodingSyncEnabled = r!(B, flag, "entropy_coding_sync_enabled_flag");
	let mut Tiles = None;
	if TilesEnabled {
		let Cols = r!(B, ue, "num_tile_columns_minus1") as usize + 1;
		let Rows = r!(B, ue, "num_tile_rows_minus1") as usize + 1;
		if Cols > 20 || Rows > 22 {
			return Err(Error::Invalid("tile count"));
		}
		let UniformSpacing = r!(B, flag, "uniform_spacing_flag");
		let (mut ColumnWidths, mut RowHeights) = (Vec::new(), Vec::new());
		if !UniformSpacing {
			for I in 0..Cols - 1 {
				ColumnWidths.push(r!(B, ue, "column_width_minus1[{}]", I) as u16 + 1);
			}
			for I in 0..Rows - 1 {
				RowHeights.push(r!(B, ue, "row_height_minus1[{}]", I) as u16 + 1);
			}
		}
		let LoopFilterAcrossTiles = r!(B, flag, "loop_filter_across_tiles_enabled_flag");
		Tiles = Some(Tiles { columns: Cols as u16, rows: Rows as u16, uniform_spacing: UniformSpacing, column_widths: ColumnWidths, row_heights: RowHeights, loop_filter_across_tiles: LoopFilterAcrossTiles });
	}
	let LoopFilterAcrossSlices = r!(B, flag, "pps_loop_filter_across_slices_enabled_flag");
	let DeblockingFilterControlPresent = r!(B, flag, "deblocking_filter_control_present_flag");
	let (mut DeblockingFilterOverrideEnabled, mut DeblockingFilterDisabled, mut BetaOffsetDiv2, mut TcOffsetDiv2) = (false, false, 0, 0);
	if DeblockingFilterControlPresent {
		DeblockingFilterOverrideEnabled = r!(B, flag, "deblocking_filter_override_enabled_flag");
		DeblockingFilterDisabled = r!(B, flag, "pps_deblocking_filter_disabled_flag");
		if !DeblockingFilterDisabled {
			BetaOffsetDiv2 = r!(B, se, "pps_beta_offset_div2");
			TcOffsetDiv2 = r!(B, se, "pps_tc_offset_div2");
			if !(-6..=6).contains(&BetaOffsetDiv2) || !(-6..=6).contains(&TcOffsetDiv2) {
				return Err(Error::Invalid("deblocking offsets"));
			}
		}
	}
	let ScalingList = if r!(B, flag, "pps_scaling_list_data_present_flag") { Some(ScalingList::read(B)?) } else { None };
	let ListsModificationPresent = r!(B, flag, "lists_modification_present_flag");
	let Log2ParallelMergeLevel = r!(B, ue, "log2_parallel_merge_level_minus2") + 2;
	if Log2ParallelMergeLevel > 6 {
		return Err(Error::Invalid("log2_parallel_merge_level_minus2"));
	}
	let SliceSegmentHeaderExtensionPresent = r!(B, flag, "slice_segment_header_extension_present_flag");
	let mut RangeExtension = None;
	if r!(B, flag, "pps_extension_present_flag") {
		let Range = r!(B, flag, "pps_range_extension_flag");
		r!(B, flag, "pps_multilayer_extension_flag");
		r!(B, flag, "pps_3d_extension_flag");
		r!(B, flag, "pps_scc_extension_flag");
		r!(B, u 4, "pps_extension_4bits");
		if Range {
			let Log2MaxTransformSkipBlockSize = if TransformSkipEnabled { r!(B, ue, "log2_max_transform_skip_block_size_minus2") as u8 + 2 } else { 2 };
			let CrossComponentPrediction = r!(B, flag, "cross_component_prediction_enabled_flag");
			let ChromaQpOffsetListEnabled = r!(B, flag, "chroma_qp_offset_list_enabled_flag");
			let (mut Depth, mut Cb, mut Cr) = (0, Vec::new(), Vec::new());
			if ChromaQpOffsetListEnabled {
				Depth = r!(B, ue, "diff_cu_chroma_qp_offset_depth") as u8;
				let N = r!(B, ue, "chroma_qp_offset_list_len_minus1") as usize + 1;
				if N > 6 {
					return Err(Error::Invalid("chroma_qp_offset_list_len_minus1"));
				}
				for I in 0..N {
					Cb.push(r!(B, se, "cb_qp_offset_list[{}]", I) as i8);
					Cr.push(r!(B, se, "cr_qp_offset_list[{}]", I) as i8);
				}
			}
			RangeExtension = Some(PpsRange {
				log2_max_transform_skip_block_size: Log2MaxTransformSkipBlockSize,
				cross_component_prediction: CrossComponentPrediction,
				chroma_qp_offset_list_enabled: ChromaQpOffsetListEnabled,
				diff_cu_chroma_qp_offset_depth: Depth,
				cb_qp_offset_list: Cb,
				cr_qp_offset_list: Cr,
				log2_sao_offset_scale_luma: r!(B, ue, "log2_sao_offset_scale_luma") as u8,
				log2_sao_offset_scale_chroma: r!(B, ue, "log2_sao_offset_scale_chroma") as u8,
			});
		}
	}
	Ok(Pps {
		id: Id as u8,
		sps_id: SpsId as u8,
		dependent_slice_segments_enabled: DependentSliceSegmentsEnabled,
		output_flag_present: OutputFlagPresent,
		num_extra_slice_header_bits: NumExtraSliceHeaderBits,
		sign_data_hiding_enabled: SignDataHidingEnabled,
		cabac_init_present: CabacInitPresent,
		num_ref_idx_l0_default_active_minus1: L0 as u8,
		num_ref_idx_l1_default_active_minus1: L1 as u8,
		init_qp_minus26: InitQpMinus26 as i8,
		constrained_intra_pred: ConstrainedIntraPred,
		transform_skip_enabled: TransformSkipEnabled,
		cu_qp_delta_enabled: CuQpDeltaEnabled,
		diff_cu_qp_delta_depth: DiffCuQpDeltaDepth,
		cb_qp_offset: CbQpOffset as i8,
		cr_qp_offset: CrQpOffset as i8,
		slice_chroma_qp_offsets_present: SliceChromaQpOffsetsPresent,
		weighted_pred: WeightedPred,
		weighted_bipred: WeightedBipred,
		transquant_bypass_enabled: TransquantBypassEnabled,
		tiles_enabled: TilesEnabled,
		entropy_coding_sync_enabled: EntropyCodingSyncEnabled,
		tiles: Tiles,
		loop_filter_across_slices: LoopFilterAcrossSlices,
		deblocking_filter_control_present: DeblockingFilterControlPresent,
		deblocking_filter_override_enabled: DeblockingFilterOverrideEnabled,
		deblocking_filter_disabled: DeblockingFilterDisabled,
		beta_offset_div2: BetaOffsetDiv2 as i8,
		tc_offset_div2: TcOffsetDiv2 as i8,
		scaling_list: ScalingList,
		lists_modification_present: ListsModificationPresent,
		log2_parallel_merge_level: Log2ParallelMergeLevel as u8,
		slice_segment_header_extension_present: SliceSegmentHeaderExtensionPresent,
		range_extension: RangeExtension,
	})

}
