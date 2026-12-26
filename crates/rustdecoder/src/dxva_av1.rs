use crate::av1::{Header, Sequence, TileEntry};

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
pub struct PicEntry {
	pub width: u32,
	pub height: u32,
	pub wmmat: [i32; 6],
	pub global_motion_flags: u8,
	pub index: u8,
	pub reserved16: u16,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Tiles {
	pub cols: u8,
	pub rows: u8,
	pub context_update_id: u16,
	pub widths: [u16; 64],
	pub heights: [u16; 64],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct LoopFilter {
	pub filter_level: [u8; 2],
	pub filter_level_u: u8,
	pub filter_level_v: u8,
	pub sharpness_level: u8,
	pub control_flags: u8,
	pub ref_deltas: [i8; 8],
	pub mode_deltas: [i8; 2],
	pub delta_lf_res: u8,
	pub frame_restoration_type: [u8; 3],
	pub log2_restoration_unit_size: [u16; 3],
	pub reserved16: u16,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Quantization {
	pub control_flags: u8,
	pub base_qindex: u8,
	pub y_dc_delta_q: i8,
	pub u_dc_delta_q: i8,
	pub v_dc_delta_q: i8,
	pub u_ac_delta_q: i8,
	pub v_ac_delta_q: i8,
	pub qm_y: u8,
	pub qm_u: u8,
	pub qm_v: u8,
	pub reserved16: u16,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Cdef {
	pub control_flags: u8,
	pub y_strengths: [u8; 8],
	pub uv_strengths: [u8; 8],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Segmentation {
	pub control_flags: u8,
	pub reserved24: [u8; 3],
	pub feature_mask: [u8; 8],
	pub feature_data: [[i16; 8]; 8],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct FilmGrain {
	pub control_flags: u16,
	pub grain_seed: u16,
	pub scaling_points_y: [[u8; 2]; 14],
	pub num_y_points: u8,
	pub scaling_points_cb: [[u8; 2]; 10],
	pub num_cb_points: u8,
	pub scaling_points_cr: [[u8; 2]; 10],
	pub num_cr_points: u8,
	pub ar_coeffs_y: [u8; 24],
	pub ar_coeffs_cb: [u8; 25],
	pub ar_coeffs_cr: [u8; 25],
	pub cb_mult: u8,
	pub cb_luma_mult: u8,
	pub cr_mult: u8,
	pub cr_luma_mult: u8,
	pub reserved8: u8,
	pub cb_offset: i16,
	pub cr_offset: i16,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PicParams {
	pub width: u32,
	pub height: u32,
	pub max_width: u32,
	pub max_height: u32,
	pub curr_pic_texture_index: u8,
	pub superres_denom: u8,
	pub bitdepth: u8,
	pub seq_profile: u8,
	pub tiles: Tiles,
	pub coding: u32,
	pub format: u8,
	pub primary_ref_frame: u8,
	pub order_hint: u8,
	pub order_hint_bits: u8,
	pub frame_refs: [PicEntry; 7],
	pub ref_frame_map_texture_index: [u8; 8],
	pub loop_filter: LoopFilter,
	pub quantization: Quantization,
	pub cdef: Cdef,
	pub interp_filter: u8,
	pub segmentation: Segmentation,
	pub film_grain: FilmGrain,
	pub reserved32: u32,
	pub status_report_feedback_number: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Tile {
	pub data_offset: u32,
	pub data_size: u32,
	pub row: u16,
	pub column: u16,
	pub reserved16: u16,
	pub anchor_frame: u8,
	pub reserved8: u8,
}

pub fn tile_bytes(V: &[Tile]) -> &[u8] {
	unsafe { std::slice::from_raw_parts(V.as_ptr() as *const u8, std::mem::size_of_val(V)) }
}

pub fn make_tiles(Entries: &[TileEntry], GroupOffset: usize) -> Vec<Tile> {
	Entries
		.iter()
		.map(|E| Tile { data_offset: (GroupOffset + E.offset) as u32, data_size: E.size as u32, row: E.row, column: E.col, reserved16: 0, anchor_frame: 0xff, reserved8: 0 })
		.collect()
}

pub struct PicInfo<'a> {
	pub seq: &'a Sequence,
	pub header: &'a Header,
	pub surface: usize,
	pub slots: [Option<usize>; 8],
	pub slot_dims: [(u32, u32); 8],
	pub feedback: u32,
}

pub fn pic_params(P: &PicInfo) -> PicParams {

	let H = P.header;
	let S = P.seq;
	let B = |X: bool| X as u32;
	let mut FrameRefs = [PicEntry { index: 0xff, ..Default::default() }; 7];
	if !H.frame_is_intra {
		for I in 0..7 {
			let Slot = H.ref_frame_idx[I] as usize;
			let Rf = I + 1;
			let mut Wmmat = [0i32; 6];
			Wmmat.copy_from_slice(&H.gm_params[Rf]);
			FrameRefs[I] = PicEntry {
				width: P.slot_dims[Slot].0,
				height: P.slot_dims[Slot].1,
				wmmat: Wmmat,
				global_motion_flags: (H.gm_type[Rf] == 0) as u8 | H.gm_type[Rf] << 1,
				index: if P.slots[Slot].is_some() { Slot as u8 } else { 0xff },
				reserved16: 0,
			};
		}
	}
	let mut Map = [0xffu8; 8];
	for I in 0..8 {
		if let Some(Sf) = P.slots[I] {
			Map[I] = Sf as u8;
		}
	}
	let mut Tiles = Tiles { cols: H.tile_cols as u8, rows: H.tile_rows as u8, context_update_id: H.context_update_tile_id as u16, widths: [0; 64], heights: [0; 64] };
	for (I, W) in H.tile_widths_sb.iter().enumerate() {
		Tiles.widths[I] = *W as u16;
	}
	for (I, V) in H.tile_heights_sb.iter().enumerate() {
		Tiles.heights[I] = *V as u16;
	}
	let Coding = B(S.use_128x128_superblock)
		| B(S.enable_intra_edge_filter) << 1
		| B(S.enable_interintra_compound) << 2
		| B(S.enable_masked_compound) << 3
		| B(H.allow_warped_motion) << 4
		| B(S.enable_dual_filter) << 5
		| B(S.enable_jnt_comp) << 6
		| B(H.allow_screen_content_tools) << 7
		| B(H.force_integer_mv) << 8
		| B(S.enable_cdef) << 9
		| B(S.enable_restoration) << 10
		| B(S.film_grain_params_present) << 11
		| B(H.allow_intrabc) << 12
		| B(H.allow_high_precision_mv) << 13
		| B(H.is_motion_mode_switchable) << 14
		| B(S.enable_filter_intra) << 15
		| B(H.disable_frame_end_update_cdf) << 16
		| B(H.disable_cdf_update) << 17
		| B(H.reference_select) << 18
		| B(H.skip_mode_present) << 19
		| B(H.reduced_tx_set) << 20
		| B(H.use_superres) << 21
		| (H.tx_mode as u32) << 22
		| B(H.use_ref_frame_mvs) << 24
		| B(S.enable_ref_frame_mvs) << 25
		| 1 << 26;
	let mut Mask = [0u8; 8];
	for (M, F) in Mask.iter_mut().zip(&H.seg.feature_enabled) {
		for (J, E) in F.iter().enumerate() {
			*M |= (*E as u8) << J;
		}
	}
	let mut LrLog2 = [0u16; 3];
	if H.uses_lr {
		LrLog2[0] = 6 + H.lr_unit_shift as u16;
		LrLog2[1] = LrLog2[0] - H.lr_uv_shift as u16;
		LrLog2[2] = LrLog2[1];
	}
	let mut Ystr = [0u8; 8];
	let mut Uvstr = [0u8; 8];
	for I in 0..8 {
		Ystr[I] = H.cdef_y_pri[I] | H.cdef_y_sec[I] << 6;
		Uvstr[I] = H.cdef_uv_pri[I] | H.cdef_uv_sec[I] << 6;
	}
	let G = &H.film_grain;
	let mut Fg = FilmGrain {
		control_flags: G.apply_grain as u16
			| (G.grain_scaling_minus_8 as u16) << 1
			| (G.chroma_scaling_from_luma as u16) << 3
			| (G.ar_coeff_lag as u16) << 4
			| (G.ar_coeff_shift_minus_6 as u16) << 6
			| (G.grain_scale_shift as u16) << 8
			| (G.overlap_flag as u16) << 10
			| (G.clip_to_restricted_range as u16) << 11
			| ((S.matrix_coefficients == 0) as u16) << 12,
		grain_seed: G.grain_seed,
		scaling_points_y: [[0; 2]; 14],
		num_y_points: G.scaling_points_y.len() as u8,
		scaling_points_cb: [[0; 2]; 10],
		num_cb_points: G.scaling_points_cb.len() as u8,
		scaling_points_cr: [[0; 2]; 10],
		num_cr_points: G.scaling_points_cr.len() as u8,
		ar_coeffs_y: [0; 24],
		ar_coeffs_cb: [0; 25],
		ar_coeffs_cr: [0; 25],
		cb_mult: G.cb_mult,
		cb_luma_mult: G.cb_luma_mult,
		cr_mult: G.cr_mult,
		cr_luma_mult: G.cr_luma_mult,
		reserved8: 0,
		cb_offset: G.cb_offset as i16,
		cr_offset: G.cr_offset as i16,
	};
	for (I, (A, C)) in G.scaling_points_y.iter().take(14).enumerate() {
		Fg.scaling_points_y[I] = [*A, *C];
	}
	for (I, (A, C)) in G.scaling_points_cb.iter().take(10).enumerate() {
		Fg.scaling_points_cb[I] = [*A, *C];
	}
	for (I, (A, C)) in G.scaling_points_cr.iter().take(10).enumerate() {
		Fg.scaling_points_cr[I] = [*A, *C];
	}
	for (I, V) in G.ar_coeffs_y_plus_128.iter().take(24).enumerate() {
		Fg.ar_coeffs_y[I] = *V;
	}
	for (I, V) in G.ar_coeffs_cb_plus_128.iter().take(25).enumerate() {
		Fg.ar_coeffs_cb[I] = *V;
	}
	for (I, V) in G.ar_coeffs_cr_plus_128.iter().take(25).enumerate() {
		Fg.ar_coeffs_cr[I] = *V;
	}
	PicParams {
		width: H.upscaled_width,
		height: H.frame_height,
		max_width: S.max_frame_width,
		max_height: S.max_frame_height,
		curr_pic_texture_index: P.surface as u8,
		superres_denom: H.superres_denom as u8,
		bitdepth: S.bit_depth,
		seq_profile: S.profile,
		tiles: Tiles,
		coding: Coding,
		format: H.frame_type | (H.show_frame as u8) << 2 | (H.showable_frame as u8) << 3 | (S.subsampling_x as u8) << 4 | (S.subsampling_y as u8) << 5 | (S.mono_chrome as u8) << 6,
		primary_ref_frame: H.primary_ref_frame,
		order_hint: H.order_hint as u8,
		order_hint_bits: S.order_hint_bits as u8,
		frame_refs: FrameRefs,
		ref_frame_map_texture_index: Map,
		loop_filter: LoopFilter {
			filter_level: [H.loop_filter_level[0], H.loop_filter_level[1]],
			filter_level_u: H.loop_filter_level[2],
			filter_level_v: H.loop_filter_level[3],
			sharpness_level: H.sharpness,
			control_flags: H.lf_delta_enabled as u8 | (H.lf_delta_update as u8) << 1 | (H.delta_lf_multi as u8) << 2 | (H.delta_lf_present as u8) << 3,
			ref_deltas: H.ref_deltas,
			mode_deltas: H.mode_deltas,
			delta_lf_res: H.delta_lf_res,
			frame_restoration_type: H.lr_type,
			log2_restoration_unit_size: LrLog2,
			reserved16: 0,
		},
		quantization: Quantization {
			control_flags: H.delta_q_present as u8 | H.delta_q_res << 1,
			base_qindex: H.base_q_idx,
			y_dc_delta_q: H.delta_q_y_dc,
			u_dc_delta_q: H.delta_q_u_dc,
			v_dc_delta_q: H.delta_q_v_dc,
			u_ac_delta_q: H.delta_q_u_ac,
			v_ac_delta_q: H.delta_q_v_ac,
			qm_y: if H.using_qmatrix { H.qm_y } else { 0xff },
			qm_u: if H.using_qmatrix { H.qm_u } else { 0xff },
			qm_v: if H.using_qmatrix { H.qm_v } else { 0xff },
			reserved16: 0,
		},
		cdef: Cdef { control_flags: H.cdef_damping_minus_3 | H.cdef_bits << 2, y_strengths: Ystr, uv_strengths: Uvstr },
		interp_filter: H.interpolation_filter,
		segmentation: Segmentation {
			control_flags: H.seg.enabled as u8 | (H.seg.update_map as u8) << 1 | (H.seg.update_data as u8) << 2 | (H.seg.temporal_update as u8) << 3,
			reserved24: [0; 3],
			feature_mask: Mask,
			feature_data: H.seg.feature_data,
		},
		film_grain: Fg,
		reserved32: 0,
		status_report_feedback_number: P.feedback,
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn layouts_match_dxva_h() {

		assert_eq!(std::mem::size_of::<PicEntry>(), 36);
		assert_eq!(std::mem::size_of::<Tiles>(), 260);
		assert_eq!(std::mem::size_of::<LoopFilter>(), 28);
		assert_eq!(std::mem::size_of::<Quantization>(), 12);
		assert_eq!(std::mem::size_of::<Cdef>(), 17);
		assert_eq!(std::mem::size_of::<Segmentation>(), 140);
		assert_eq!(std::mem::size_of::<FilmGrain>(), 158);
		assert_eq!(std::mem::size_of::<PicParams>(), 912);
		assert_eq!(std::mem::size_of::<Tile>(), 16);

	}
}
