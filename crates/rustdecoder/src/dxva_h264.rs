use crate::dpb::RefMark;
use crate::h264::{Matrices, Pps, SliceHeader, Sps};
use crate::h264_dpb::{Pic, Started};

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PicParams {
	pub frame_width_in_mbs_minus1: u16,
	pub frame_height_in_mbs_minus1: u16,
	pub curr_pic: u8,
	pub num_ref_frames: u8,
	pub bit_fields: u16,
	pub bit_depth_luma_minus8: u8,
	pub bit_depth_chroma_minus8: u8,
	pub reserved16_bits: u16,
	pub status_report_feedback_number: u32,
	pub ref_frame_list: [u8; 16],
	pub curr_field_order_cnt: [i32; 2],
	pub field_order_cnt_list: [[i32; 2]; 16],
	pub pic_init_qs_minus26: i8,
	pub chroma_qp_index_offset: i8,
	pub second_chroma_qp_index_offset: i8,
	pub continuation_flag: u8,
	pub pic_init_qp_minus26: i8,
	pub num_ref_idx_l0_active_minus1: u8,
	pub num_ref_idx_l1_active_minus1: u8,
	pub reserved8_bits_a: u8,
	pub frame_num_list: [u16; 16],
	pub used_for_reference_flags: u32,
	pub non_existing_frame_flags: u16,
	pub frame_num: u16,
	pub log2_max_frame_num_minus4: u8,
	pub pic_order_cnt_type: u8,
	pub log2_max_pic_order_cnt_lsb_minus4: u8,
	pub delta_pic_order_always_zero_flag: u8,
	pub direct_8x8_inference_flag: u8,
	pub entropy_coding_mode_flag: u8,
	pub pic_order_present_flag: u8,
	pub num_slice_groups_minus1: u8,
	pub slice_group_map_type: u8,
	pub deblocking_filter_control_present_flag: u8,
	pub redundant_pic_cnt_present_flag: u8,
	pub reserved8_bits_b: u8,
	pub slice_group_change_rate_minus1: u16,
	pub slice_group_map: [u8; 810],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct QMatrix {
	pub lists4x4: [[u8; 16]; 6],
	pub lists8x8: [[u8; 64]; 2],
}

fn entry(Surface: usize, LongTerm: bool) -> u8 {
	(Surface as u8 & 0x7f) | ((LongTerm as u8) << 7)
}

pub struct PicInfo<'a> {
	pub sps: &'a Sps,
	pub pps: &'a Pps,
	pub sh: &'a SliceHeader,
	pub started: &'a Started,
	pub intra: bool,
	pub surface: usize,
	pub refs: &'a [&'a Pic],
	pub feedback: u32,
}

pub fn pic_params(P: &PicInfo) -> PicParams {

	let (Sps, Pps) = (P.sps, P.pps);
	let B = |V: bool| V as u16;
	let mut Pp: PicParams = unsafe { std::mem::zeroed() };
	Pp.frame_width_in_mbs_minus1 = (Sps.width_mbs - 1) as u16;
	Pp.frame_height_in_mbs_minus1 = (Sps.height_mbs - 1) as u16;
	Pp.curr_pic = entry(P.surface, P.sh.field_pic && P.sh.bottom_field);
	Pp.num_ref_frames = Sps.max_num_ref_frames;
	Pp.bit_fields = B(P.sh.field_pic)
		| B(Sps.mbaff && !P.sh.field_pic) << 1
		| B(Sps.separate_colour_plane) << 2
		| (Sps.chroma_format_idc as u16) << 4
		| B(P.sh.nal_ref_idc != 0) << 6
		| B(Pps.constrained_intra_pred) << 7
		| B(Pps.weighted_pred) << 8
		| (Pps.weighted_bipred_idc as u16) << 9
		| 1 << 11
		| B(Sps.frame_mbs_only) << 12
		| B(Pps.transform_8x8_mode) << 13
		| B(Sps.level_idc >= 31) << 14
		| B(P.intra) << 15;
	Pp.bit_depth_luma_minus8 = Sps.bit_depth_luma - 8;
	Pp.bit_depth_chroma_minus8 = Sps.bit_depth_chroma - 8;
	Pp.reserved16_bits = 3;
	Pp.status_report_feedback_number = P.feedback;
	Pp.ref_frame_list = [0xff; 16];
	Pp.curr_field_order_cnt = match (P.sh.field_pic, P.sh.bottom_field) {
		(false, _) => [P.started.top_poc, P.started.bottom_poc],
		(true, false) => [P.started.top_poc, 0],
		(true, true) => [0, P.started.bottom_poc],
	};
	let mut Used = 0u32;
	for (I, R) in P.refs.iter().take(16).enumerate() {
		let Long = R.mark() == RefMark::Long;
		Pp.ref_frame_list[I] = entry(R.surface, Long);
		let (Top, Bottom) = (R.marks[0] != RefMark::Unused, R.marks[1] != RefMark::Unused);
		Pp.field_order_cnt_list[I] = [if Top { R.top_poc } else { 0 }, if Bottom { R.bottom_poc } else { 0 }];
		Pp.frame_num_list[I] = if Long { R.long_idx as u16 } else { R.frame_num as u16 };
		Used |= (Top as u32 | (Bottom as u32) << 1) << (2 * I);
	}
	Pp.used_for_reference_flags = Used;
	Pp.pic_init_qs_minus26 = Pps.pic_init_qs_minus26;
	Pp.chroma_qp_index_offset = Pps.chroma_qp_index_offset;
	Pp.second_chroma_qp_index_offset = Pps.second_chroma_qp_index_offset;
	Pp.continuation_flag = 1;
	Pp.pic_init_qp_minus26 = Pps.pic_init_qp_minus26;
	Pp.num_ref_idx_l0_active_minus1 = Pps.num_ref_idx_l0_default - 1;
	Pp.num_ref_idx_l1_active_minus1 = Pps.num_ref_idx_l1_default - 1;
	Pp.frame_num = P.sh.frame_num as u16;
	Pp.log2_max_frame_num_minus4 = Sps.log2_max_frame_num - 4;
	Pp.pic_order_cnt_type = Sps.poc_type;
	Pp.log2_max_pic_order_cnt_lsb_minus4 = Sps.log2_max_poc_lsb.saturating_sub(4);
	Pp.delta_pic_order_always_zero_flag = Sps.delta_pic_order_always_zero as u8;
	Pp.direct_8x8_inference_flag = Sps.direct_8x8_inference as u8;
	Pp.entropy_coding_mode_flag = Pps.entropy_coding_mode as u8;
	Pp.pic_order_present_flag = Pps.bottom_field_pic_order_in_frame_present as u8;
	Pp.deblocking_filter_control_present_flag = Pps.deblocking_filter_control_present as u8;
	Pp.redundant_pic_cnt_present_flag = Pps.redundant_pic_cnt_present as u8;
	Pp

}

pub fn qmatrix(M: &Matrices) -> QMatrix {
	QMatrix { lists4x4: M.l4, lists8x8: M.l8 }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn layouts_match_dxva_h() {

		assert_eq!(std::mem::size_of::<QMatrix>(), 224);
		assert_eq!(std::mem::size_of::<PicParams>(), 1040);

	}
}
