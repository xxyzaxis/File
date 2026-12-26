use crate::vp9::Header;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Segmentation {
	pub flags: u8,
	pub tree_probs: [u8; 7],
	pub pred_probs: [u8; 3],
	pub feature_data: [[i16; 4]; 8],
	pub feature_mask: [u8; 8],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PicParams {
	pub curr_pic: u8,
	pub profile: u8,
	pub format_and_picture_flags: u16,
	pub width: u32,
	pub height: u32,
	pub bit_depth_minus8_luma: u8,
	pub bit_depth_minus8_chroma: u8,
	pub interp_filter: u8,
	pub reserved8: u8,
	pub ref_frame_map: [u8; 8],
	pub ref_frame_coded_width: [u32; 8],
	pub ref_frame_coded_height: [u32; 8],
	pub frame_refs: [u8; 3],
	pub ref_frame_sign_bias: [i8; 4],
	pub filter_level: i8,
	pub sharpness_level: u8,
	pub control_flags: u8,
	pub ref_deltas: [i8; 4],
	pub mode_deltas: [i8; 2],
	pub base_qindex: i16,
	pub y_dc_delta_q: i8,
	pub uv_dc_delta_q: i8,
	pub uv_ac_delta_q: i8,
	pub segments: Segmentation,
	pub log2_tile_cols: u8,
	pub log2_tile_rows: u8,
	pub uncompressed_header_size: u16,
	pub first_partition_size: u16,
	pub reserved16: u16,
	pub reserved32: u32,
	pub status_report_feedback_number: u32,
}

pub struct PicInfo<'a> {
	pub header: &'a Header,
	pub surface: usize,
	pub slots: [Option<usize>; 8],
	pub slot_dims: [(u32, u32); 8],
	pub use_prev_mvs: bool,
	pub feedback: u32,
}

pub fn pic_params(P: &PicInfo) -> PicParams {

	let H = P.header;
	let B = |X: bool| X as u16;
	let mut RefFrameMap = [0xffu8; 8];
	let mut Rw = [0u32; 8];
	let mut Rh = [0u32; 8];
	for I in 0..8 {
		if let Some(S) = P.slots[I] {
			RefFrameMap[I] = S as u8 & 0x7f;
			Rw[I] = P.slot_dims[I].0;
			Rh[I] = P.slot_dims[I].1;
		}
	}
	let mut FrameRefs = [0xffu8; 3];
	if !H.is_intra() {
		for I in 0..3 {
			FrameRefs[I] = RefFrameMap[H.ref_frame_idx[I] as usize];
		}
	}
	let Seg = &H.seg;
	let mut Mask = [0u8; 8];
	for (M, F) in Mask.iter_mut().zip(&Seg.feature_enabled) {
		*M = F[0] as u8 | (F[1] as u8) << 1 | (F[2] as u8) << 2 | (F[3] as u8) << 3;
	}
	PicParams {
		curr_pic: P.surface as u8 & 0x7f,
		profile: H.profile,
		format_and_picture_flags: B(!H.key_frame)
			| B(H.show_frame) << 1
			| B(H.error_resilient) << 2
			| B(H.subsampling_x) << 3
			| B(H.subsampling_y) << 4
			| B(H.refresh_frame_context) << 6
			| B(H.frame_parallel_decoding) << 7
			| B(H.intra_only) << 8
			| (H.frame_context_idx as u16) << 9
			| (H.reset_frame_context as u16) << 11
			| B(H.allow_high_precision_mv) << 13,
		width: H.width,
		height: H.height,
		bit_depth_minus8_luma: H.bit_depth - 8,
		bit_depth_minus8_chroma: H.bit_depth - 8,
		interp_filter: H.interp_filter,
		reserved8: 0,
		ref_frame_map: RefFrameMap,
		ref_frame_coded_width: Rw,
		ref_frame_coded_height: Rh,
		frame_refs: FrameRefs,
		ref_frame_sign_bias: [H.sign_bias[0] as i8, H.sign_bias[1] as i8, H.sign_bias[2] as i8, H.sign_bias[3] as i8],
		filter_level: H.filter_level as i8,
		sharpness_level: H.sharpness,
		control_flags: H.lf_delta_enabled as u8 | (H.lf_delta_update as u8) << 1 | (P.use_prev_mvs as u8) << 2,
		ref_deltas: H.ref_deltas,
		mode_deltas: H.mode_deltas,
		base_qindex: H.base_qindex as i16,
		y_dc_delta_q: H.y_dc_delta_q,
		uv_dc_delta_q: H.uv_dc_delta_q,
		uv_ac_delta_q: H.uv_ac_delta_q,
		segments: Segmentation {
			flags: Seg.enabled as u8 | (Seg.update_map as u8) << 1 | (Seg.temporal_update as u8) << 2 | (Seg.abs_delta as u8) << 3,
			tree_probs: Seg.tree_probs,
			pred_probs: Seg.pred_probs,
			feature_data: Seg.feature_data,
			feature_mask: Mask,
		},
		log2_tile_cols: H.log2_tile_cols,
		log2_tile_rows: H.log2_tile_rows,
		uncompressed_header_size: H.uncompressed_size as u16,
		first_partition_size: H.compressed_header_size,
		reserved16: 0,
		reserved32: 0,
		status_report_feedback_number: P.feedback,
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn layouts_match_dxva_h() {

		assert_eq!(std::mem::size_of::<Segmentation>(), 1 + 7 + 3 + 64 + 8);
		assert_eq!(std::mem::size_of::<PicParams>(), 208);

	}
}
