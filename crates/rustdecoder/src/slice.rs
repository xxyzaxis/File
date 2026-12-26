use crate::bits::BitReader;
use crate::hevc::{NalHeader, Pps, Sps, StRps, nal_type};
use crate::{Error, Result, r};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongTermRef {
	pub poc_lsb: u32,
	pub used_by_curr: bool,
	pub msb_present: bool,
	pub delta_poc_msb_cycle: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
	pub first_slice_segment_in_pic: bool,
	pub no_output_of_prior_pics: bool,
	pub pps_id: u8,
	pub slice_type: u32,
	pub pic_output: bool,
	pub poc_lsb: u32,
	pub st_rps: StRps,
	pub st_rps_sps_idx: Option<usize>,
	pub st_rps_bits: u32,
	pub st_rps_ref_num_delta_pocs: usize,
	pub long_term: Vec<LongTermRef>,
}

fn ceil_log2(N: usize) -> u32 {
	if N <= 1 { 0 } else { usize::BITS - (N - 1).leading_zeros() }
}

pub fn slice_header<'a>(
	B: &mut BitReader,
	Nal: &NalHeader,
	PpsOf: impl Fn(u8) -> Option<&'a Pps>,
	SpsOf: impl Fn(u8) -> Option<&'a Sps>,
) -> Result<SliceHeader> {

	let First = r!(B, flag, "first_slice_segment_in_pic_flag");
	let Irap = (nal_type::BLA_W_LP..=nal_type::RSV_IRAP_23).contains(&Nal.nal_unit_type);
	let NoOutputOfPriorPics = Irap && r!(B, flag, "no_output_of_prior_pics_flag");
	let PpsId = r!(B, ue, "slice_pic_parameter_set_id");
	let mut h = SliceHeader {
		first_slice_segment_in_pic: First,
		no_output_of_prior_pics: NoOutputOfPriorPics,
		pps_id: PpsId.min(255) as u8,
		slice_type: 0,
		pic_output: true,
		poc_lsb: 0,
		st_rps: StRps::default(),
		st_rps_sps_idx: None,
		st_rps_bits: 0,
		st_rps_ref_num_delta_pocs: 0,
		long_term: Vec::new(),
	};
	if !First {
		return Ok(h);
	}
	let Pps = PpsOf(h.pps_id).ok_or(Error::Invalid("slice refers to a missing PPS"))?;
	let Sps = SpsOf(Pps.sps_id).ok_or(Error::Invalid("slice refers to a missing SPS"))?;
	for I in 0..Pps.num_extra_slice_header_bits {
		r!(B, flag, "slice_reserved_flag[{}]", I);
	}
	h.slice_type = r!(B, ue, "slice_type");
	if Pps.output_flag_present {
		h.pic_output = r!(B, flag, "pic_output_flag");
	}
	if Sps.separate_colour_plane {
		r!(B, u 2, "colour_plane_id");
	}
	let Idr = matches!(Nal.nal_unit_type, nal_type::IDR_W_RADL | nal_type::IDR_N_LP);
	if Idr {
		return Ok(h);
	}
	h.poc_lsb = r!(B, u Sps.log2_max_poc_lsb as u32, "slice_pic_order_cnt_lsb");
	let N = Sps.st_rps.len();
	if !r!(B, flag, "short_term_ref_pic_set_sps_flag") {
		let Start = B.position();
		let (Rps, Rf) = StRps::read_with_ref(B, N, N, &Sps.st_rps)?;
		h.st_rps_bits = (B.position() - Start) as u32;
		h.st_rps_ref_num_delta_pocs = Rf;
		h.st_rps = Rps;
	} else {
		if N == 0 {
			return Err(Error::Invalid("short_term_ref_pic_set_sps_flag without sets"));
		}
		let Idx = if N > 1 { r!(B, u ceil_log2(N), "short_term_ref_pic_set_idx") as usize } else { 0 };
		h.st_rps = Sps.st_rps.get(Idx).ok_or(Error::Invalid("short_term_ref_pic_set_idx"))?.clone();
		h.st_rps_sps_idx = Some(Idx);
	}
	if Sps.long_term_refs_present {
		let Cand = Sps.lt_ref_pics.len();
		let NumSps = if Cand > 0 { r!(B, ue, "num_long_term_sps") as usize } else { 0 };
		let NumPics = r!(B, ue, "num_long_term_pics") as usize;
		if NumSps > Cand || NumSps + NumPics > 32 {
			return Err(Error::Invalid("long-term picture count"));
		}
		let mut PrevCycle = 0u32;
		for I in 0..NumSps + NumPics {
			let (PocLsb, Used) = if I < NumSps {
				let Idx = if Cand > 1 { r!(B, u ceil_log2(Cand), "lt_idx_sps[{}]", I) as usize } else { 0 };
				*Sps.lt_ref_pics.get(Idx).ok_or(Error::Invalid("lt_idx_sps"))?
			} else {
				let Lsb = r!(B, u Sps.log2_max_poc_lsb as u32, "poc_lsb_lt[{}]", I);
				(Lsb, r!(B, flag, "used_by_curr_pic_lt_flag[{}]", I))
			};
			let MsbPresent = r!(B, flag, "delta_poc_msb_present_flag[{}]", I);
			let mut Cycle = if MsbPresent { r!(B, ue, "delta_poc_msb_cycle_lt[{}]", I) } else { 0 };
			if I != 0 && I != NumSps {
				Cycle = Cycle.wrapping_add(PrevCycle);
			}
			PrevCycle = Cycle;
			h.long_term.push(LongTermRef { poc_lsb: PocLsb, used_by_curr: Used, msb_present: MsbPresent, delta_poc_msb_cycle: Cycle });
		}
	}
	Ok(h)

}
