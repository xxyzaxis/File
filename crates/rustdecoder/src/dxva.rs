use crate::dpb::{Pic, PicKind, RefMark, RefSets};
use crate::hevc::{Pps, ScalingList, Sps};
use crate::slice::SliceHeader;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PicParams {
	pub pic_width_in_min_cbs_y: u16,
	pub pic_height_in_min_cbs_y: u16,
	pub format_and_sequence_flags: u16,
	pub curr_pic: u8,
	pub sps_max_dec_pic_buffering_minus1: u8,
	pub log2_min_luma_coding_block_size_minus3: u8,
	pub log2_diff_max_min_luma_coding_block_size: u8,
	pub log2_min_transform_block_size_minus2: u8,
	pub log2_diff_max_min_transform_block_size: u8,
	pub max_transform_hierarchy_depth_inter: u8,
	pub max_transform_hierarchy_depth_intra: u8,
	pub num_short_term_ref_pic_sets: u8,
	pub num_long_term_ref_pics_sps: u8,
	pub num_ref_idx_l0_default_active_minus1: u8,
	pub num_ref_idx_l1_default_active_minus1: u8,
	pub init_qp_minus26: i8,
	pub num_delta_pocs_of_ref_rps_idx: u8,
	pub num_bits_for_short_term_rps_in_slice: u16,
	pub reserved_bits2: u16,
	pub coding_param_tool_flags: u32,
	pub coding_setting_picture_property_flags: u32,
	pub pps_cb_qp_offset: i8,
	pub pps_cr_qp_offset: i8,
	pub num_tile_columns_minus1: u8,
	pub num_tile_rows_minus1: u8,
	pub column_width_minus1: [u16; 19],
	pub row_height_minus1: [u16; 21],
	pub diff_cu_qp_delta_depth: u8,
	pub pps_beta_offset_div2: i8,
	pub pps_tc_offset_div2: i8,
	pub log2_parallel_merge_level_minus2: u8,
	pub curr_pic_order_cnt_val: i32,
	pub ref_pic_list: [u8; 15],
	pub reserved_bits5: u8,
	pub pic_order_cnt_val_list: [i32; 15],
	pub ref_pic_set_st_curr_before: [u8; 8],
	pub ref_pic_set_st_curr_after: [u8; 8],
	pub ref_pic_set_lt_curr: [u8; 8],
	pub reserved_bits6: u16,
	pub reserved_bits7: u16,
	pub status_report_feedback_number: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct QMatrix {
	pub lists0: [[u8; 16]; 6],
	pub lists1: [[u8; 64]; 6],
	pub lists2: [[u8; 64]; 6],
	pub lists3: [[u8; 64]; 2],
	pub dc_coef_size_id2: [u8; 6],
	pub dc_coef_size_id3: [u8; 2],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct SliceShort {
	pub bs_nal_unit_data_location: u32,
	pub slice_bytes_in_buffer: u32,
	pub bad_slice_chopping: u16,
}

pub fn bytes_of<T: Copy>(V: &T) -> &[u8] {
	unsafe { std::slice::from_raw_parts(V as *const T as *const u8, std::mem::size_of::<T>()) }
}

pub fn slice_bytes(V: &[SliceShort]) -> &[u8] {
	unsafe { std::slice::from_raw_parts(V.as_ptr() as *const u8, std::mem::size_of_val(V)) }
}

fn entry(Surface: usize, LongTerm: bool) -> u8 {
	(Surface as u8 & 0x7f) | ((LongTerm as u8) << 7)
}

pub struct PicInfo<'a> {
	pub sps: &'a Sps,
	pub pps: &'a Pps,
	pub kind: PicKind,
	pub sh: &'a SliceHeader,
	pub poc: i32,
	pub surface: usize,
	pub refs: &'a [&'a Pic],
	pub sets: &'a RefSets,
	pub feedback: u32,
}

pub fn pic_params(P: &PicInfo) -> PicParams {

	let (Sps, Pps, Sh) = (P.sps, P.pps, P.sh);
	let B = |V: bool| V as u32;
	let mut Pp: PicParams = unsafe { std::mem::zeroed() };
	Pp.pic_width_in_min_cbs_y = (Sps.width >> Sps.log2_min_cb_size) as u16;
	Pp.pic_height_in_min_cbs_y = (Sps.height >> Sps.log2_min_cb_size) as u16;
	Pp.format_and_sequence_flags = (Sps.chroma_format_idc as u16)
		| (Sps.separate_colour_plane as u16) << 2
		| ((Sps.bit_depth_luma - 8) as u16) << 3
		| ((Sps.bit_depth_chroma - 8) as u16) << 6
		| ((Sps.log2_max_poc_lsb - 4) as u16) << 9
		| ((Sps.max_num_reorder_pics == 0) as u16) << 13;
	Pp.curr_pic = entry(P.surface, false);
	Pp.sps_max_dec_pic_buffering_minus1 = Sps.max_dec_pic_buffering_minus1;
	Pp.log2_min_luma_coding_block_size_minus3 = Sps.log2_min_cb_size - 3;
	Pp.log2_diff_max_min_luma_coding_block_size = Sps.log2_diff_max_min_cb_size;
	Pp.log2_min_transform_block_size_minus2 = Sps.log2_min_tb_size - 2;
	Pp.log2_diff_max_min_transform_block_size = Sps.log2_diff_max_min_tb_size;
	Pp.max_transform_hierarchy_depth_inter = Sps.max_transform_hierarchy_depth_inter;
	Pp.max_transform_hierarchy_depth_intra = Sps.max_transform_hierarchy_depth_intra;
	Pp.num_short_term_ref_pic_sets = Sps.st_rps.len() as u8;
	Pp.num_long_term_ref_pics_sps = Sps.lt_ref_pics.len() as u8;
	Pp.num_ref_idx_l0_default_active_minus1 = Pps.num_ref_idx_l0_default_active_minus1;
	Pp.num_ref_idx_l1_default_active_minus1 = Pps.num_ref_idx_l1_default_active_minus1;
	Pp.init_qp_minus26 = Pps.init_qp_minus26;
	Pp.num_delta_pocs_of_ref_rps_idx = Sh.st_rps_ref_num_delta_pocs as u8;
	Pp.num_bits_for_short_term_rps_in_slice = Sh.st_rps_bits as u16;

	let Pcm = Sps.pcm.as_ref();
	Pp.coding_param_tool_flags = B(Sps.scaling_list_enabled)
		| B(Sps.amp_enabled) << 1
		| B(Sps.sao_enabled) << 2
		| B(Pcm.is_some()) << 3
		| Pcm.map_or(0, |C| (C.bit_depth_luma as u32 - 1) << 4 | (C.bit_depth_chroma as u32 - 1) << 8 | (C.log2_min_size as u32 - 3) << 12 | (C.log2_diff_max_min_size as u32) << 14 | B(C.loop_filter_disabled) << 16)
		| B(Sps.long_term_refs_present) << 17
		| B(Sps.temporal_mvp_enabled) << 18
		| B(Sps.strong_intra_smoothing) << 19
		| B(Pps.dependent_slice_segments_enabled) << 20
		| B(Pps.output_flag_present) << 21
		| (Pps.num_extra_slice_header_bits as u32) << 22
		| B(Pps.sign_data_hiding_enabled) << 25
		| B(Pps.cabac_init_present) << 26;

	let Tiles = Pps.tiles.as_ref();
	Pp.coding_setting_picture_property_flags = B(Pps.constrained_intra_pred)
		| B(Pps.transform_skip_enabled) << 1
		| B(Pps.cu_qp_delta_enabled) << 2
		| B(Pps.slice_chroma_qp_offsets_present) << 3
		| B(Pps.weighted_pred) << 4
		| B(Pps.weighted_bipred) << 5
		| B(Pps.transquant_bypass_enabled) << 6
		| B(Pps.tiles_enabled) << 7
		| B(Pps.entropy_coding_sync_enabled) << 8
		| B(Tiles.is_some_and(|t| t.uniform_spacing)) << 9
		| B(Tiles.is_some_and(|t| t.loop_filter_across_tiles)) << 10
		| B(Pps.loop_filter_across_slices) << 11
		| B(Pps.deblocking_filter_override_enabled) << 12
		| B(Pps.deblocking_filter_disabled) << 13
		| B(Pps.lists_modification_present) << 14
		| B(Pps.slice_segment_header_extension_present) << 15
		| B(P.kind.is_irap()) << 16
		| B(P.kind.is_idr()) << 17
		| B(P.kind.is_irap()) << 18;

	Pp.pps_cb_qp_offset = Pps.cb_qp_offset;
	Pp.pps_cr_qp_offset = Pps.cr_qp_offset;
	if let Some(t) = Tiles {
		Pp.num_tile_columns_minus1 = (t.columns - 1) as u8;
		Pp.num_tile_rows_minus1 = (t.rows - 1) as u8;
		let Ctb = Sps.log2_ctb_size() as u32;
		let Wc = (Sps.width + (1 << Ctb) - 1) >> Ctb;
		let Hc = (Sps.height + (1 << Ctb) - 1) >> Ctb;
		let (Cols, Rows) = (t.columns as u32, t.rows as u32);
		let (mut UsedW, mut UsedH) = (0u32, 0u32);
		for I in 0..(Cols - 1) as usize {
			let W = if t.uniform_spacing { (I as u32 + 1) * Wc / Cols - I as u32 * Wc / Cols } else { t.column_widths[I] as u32 };
			UsedW += W;
			if I < 19 {
				Pp.column_width_minus1[I] = (W - 1) as u16;
			}
		}
		let _ = UsedW;
		for I in 0..(Rows - 1) as usize {
			let H = if t.uniform_spacing { (I as u32 + 1) * Hc / Rows - I as u32 * Hc / Rows } else { t.row_heights[I] as u32 };
			UsedH += H;
			if I < 21 {
				Pp.row_height_minus1[I] = (H - 1) as u16;
			}
		}
		let _ = UsedH;
	}
	Pp.diff_cu_qp_delta_depth = Pps.diff_cu_qp_delta_depth;
	Pp.pps_beta_offset_div2 = Pps.beta_offset_div2;
	Pp.pps_tc_offset_div2 = Pps.tc_offset_div2;
	Pp.log2_parallel_merge_level_minus2 = Pps.log2_parallel_merge_level - 2;
	Pp.curr_pic_order_cnt_val = P.poc;

	Pp.ref_pic_list = [0xff; 15];
	for (I, R) in P.refs.iter().take(15).enumerate() {
		Pp.ref_pic_list[I] = entry(R.surface, R.mark == RefMark::Long);
		Pp.pic_order_cnt_val_list[I] = R.poc;
	}
	let IndexOf = |Surface: usize| P.refs.iter().take(15).position(|R| R.surface == Surface).map_or(0xff, |I| I as u8);
	let Fill = |Dst: &mut [u8; 8], Src: &[usize]| {
		*Dst = [0xff; 8];
		for (D, &S) in Dst.iter_mut().zip(Src) {
			*D = IndexOf(S);
		}
	};
	Fill(&mut Pp.ref_pic_set_st_curr_before, &P.sets.st_curr_before);
	Fill(&mut Pp.ref_pic_set_st_curr_after, &P.sets.st_curr_after);
	Fill(&mut Pp.ref_pic_set_lt_curr, &P.sets.lt_curr);
	Pp.status_report_feedback_number = P.feedback;
	Pp

}

pub fn qmatrix(Sps: &Sps, Pps: &Pps) -> Option<QMatrix> {

	if !Sps.scaling_list_enabled {
		return None;
	}
	let Default;
	let Sl: &ScalingList = match (&Pps.scaling_list, &Sps.scaling_list) {
		(Some(L), _) | (None, Some(L)) => L,
		(None, None) => {
			Default = ScalingList::default();
			&Default
		}
	};
	Some(QMatrix {
		lists0: Sl.s4,
		lists1: Sl.s8,
		lists2: Sl.s16,
		lists3: Sl.s32,
		dc_coef_size_id2: Sl.dc16,
		dc_coef_size_id3: Sl.dc32,
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn layouts_match_dxva_h() {

		assert_eq!(std::mem::size_of::<QMatrix>(), 1000);
		assert_eq!(std::mem::size_of::<SliceShort>(), 10);
		assert_eq!(std::mem::size_of::<PicParams>(), 232);

	}
}
