use crate::bits::BitReader;
use crate::{Error, Result};

pub mod nal_type {
	pub const SLICE: u8 = 1;
	pub const DPA: u8 = 2;
	pub const DPC: u8 = 4;
	pub const IDR: u8 = 5;
	pub const SPS: u8 = 7;
	pub const PPS: u8 = 8;
	pub const END_OF_SEQUENCE: u8 = 10;
}

pub fn nal_unit_type(Unit: &[u8]) -> Option<u8> {
	Unit.first().map(|B| B & 0x1f)
}

pub fn nal_ref_idc(Unit: &[u8]) -> u8 {
	Unit.first().map_or(0, |B| (B >> 5) & 3)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListSpec {
	Absent,
	Default,
	Explicit(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalingSpec {
	pub lists: Vec<ListSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matrices {
	pub l4: [[u8; 16]; 6],
	pub l8: [[u8; 64]; 2],
}

const DEFAULT_4X4_INTRA: [u8; 16] = [6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42];
const DEFAULT_4X4_INTER: [u8; 16] = [10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34];
const DEFAULT_8X8_INTRA: [u8; 64] = [
	6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31, 31, 31,
	31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
];
const DEFAULT_8X8_INTER: [u8; 64] = [
	9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22, 22, 22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27, 27,
	27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
];

impl Matrices {
	pub fn flat() -> Self {
		Self { l4: [[16; 16]; 6], l8: [[16; 64]; 2] }
	}

	pub fn defaults() -> Self {
		Self {
			l4: [DEFAULT_4X4_INTRA, DEFAULT_4X4_INTRA, DEFAULT_4X4_INTRA, DEFAULT_4X4_INTER, DEFAULT_4X4_INTER, DEFAULT_4X4_INTER],
			l8: [DEFAULT_8X8_INTRA, DEFAULT_8X8_INTER],
		}
	}
}

impl ScalingSpec {
	fn resolve(&self, Fallback: &Matrices) -> Matrices {

		let D = Matrices::defaults();
		let mut Out = Matrices::flat();
		for I in 0..6 {
			Out.l4[I] = match self.lists.get(I) {
				Some(ListSpec::Explicit(V)) => V.clone().try_into().unwrap_or([16; 16]),
				Some(ListSpec::Default) => D.l4[I],
				_ if I == 0 || I == 3 => Fallback.l4[I],
				_ => Out.l4[I - 1],
			};
		}
		for I in 0..2 {
			Out.l8[I] = match self.lists.get(6 + I) {
				Some(ListSpec::Explicit(V)) => V.clone().try_into().unwrap_or([16; 64]),
				Some(ListSpec::Default) => D.l8[I],
				_ => Fallback.l8[I],
			};
		}
		Out

	}
}

pub fn matrices(Sps: &Sps, Pps: &Pps) -> Matrices {

	let SpsM = match &Sps.scaling {
		Some(S) => S.resolve(&Matrices::defaults()),
		None => Matrices::flat(),
	};
	match &Pps.scaling {
		Some(S) => {
			let Defaults = Matrices::defaults();
			S.resolve(if Sps.scaling.is_some() { &SpsM } else { &Defaults })
		}
		None => SpsM,
	}

}

fn scaling_spec(B: &mut BitReader, Count: usize) -> Result<ScalingSpec> {

	let mut Lists = Vec::with_capacity(Count);
	for I in 0..Count {
		if !B.flag()? {
			Lists.push(ListSpec::Absent);
			continue;
		}
		let Size = if I < 6 { 16 } else { 64 };
		let (mut Last, mut Next) = (8i32, 8i32);
		let mut V = Vec::with_capacity(Size);
		let mut UseDefault = false;
		for J in 0..Size {
			if Next != 0 {
				let Delta = B.se()?;
				Next = (Last + Delta + 256).rem_euclid(256);
				UseDefault = J == 0 && Next == 0;
			}
			let Cur = if Next == 0 { Last } else { Next };
			V.push(Cur as u8);
			Last = Cur;
		}
		Lists.push(if UseDefault { ListSpec::Default } else { ListSpec::Explicit(V) });
	}
	Ok(ScalingSpec { lists: Lists })

}

#[derive(Debug, Clone, Default)]
pub struct Sps {
	pub profile_idc: u8,
	pub constraint_flags: u8,
	pub level_idc: u8,
	pub id: u8,
	pub chroma_format_idc: u8,
	pub separate_colour_plane: bool,
	pub bit_depth_luma: u8,
	pub bit_depth_chroma: u8,
	pub transform_bypass: bool,
	pub scaling: Option<ScalingSpec>,
	pub log2_max_frame_num: u8,
	pub poc_type: u8,
	pub log2_max_poc_lsb: u8,
	pub delta_pic_order_always_zero: bool,
	pub offset_for_non_ref_pic: i32,
	pub offset_for_top_to_bottom_field: i32,
	pub offset_for_ref_frame: Vec<i32>,
	pub max_num_ref_frames: u8,
	pub gaps_in_frame_num_allowed: bool,
	pub width_mbs: u32,
	pub height_mbs: u32,
	pub frame_mbs_only: bool,
	pub mbaff: bool,
	pub direct_8x8_inference: bool,
	pub crop: (u32, u32, u32, u32),
	pub max_num_reorder_frames: Option<u8>,
	pub max_dec_frame_buffering: Option<u8>,
	pub sar: (u16, u16),
}

impl Sps {
	pub fn coded_size(&self) -> (u32, u32) {
		(self.width_mbs * 16, self.height_mbs * 16)
	}

	pub fn display_size(&self) -> (u32, u32) {

		let (W, h) = self.coded_size();
		(W - self.crop.0 - self.crop.1, h - self.crop.2 - self.crop.3)

	}

	pub fn level_dpb_frames(&self) -> usize {

		let MaxDpbMbs: u32 = match self.level_idc {
			9 | 10 => 396,
			11 if self.constraint_flags & 0x10 != 0 && matches!(self.profile_idc, 66 | 77 | 88) => 396,
			11 => 900,
			12 | 13 | 20 => 2376,
			21 => 4752,
			22 | 30 => 8100,
			31 => 18000,
			32 => 20480,
			40 | 41 => 32768,
			42 => 34816,
			50 => 110400,
			_ => 184320,
		};
		((MaxDpbMbs / (self.width_mbs * self.height_mbs).max(1)) as usize).clamp(1, 16)

	}

	pub fn dpb_size(&self) -> usize {

		let Base = self.max_dec_frame_buffering.map_or_else(|| self.level_dpb_frames(), |N| N as usize);
		Base.max(self.max_num_ref_frames as usize).clamp(1, 16)

	}
}

const SAR: [(u16, u16); 17] = [(0, 0), (1, 1), (12, 11), (10, 11), (16, 11), (40, 33), (24, 11), (20, 11), (32, 11), (80, 33), (18, 11), (15, 11), (64, 33), (160, 99), (4, 3), (3, 2), (2, 1)];

fn hrd(B: &mut BitReader) -> Result<()> {

	let CpbCnt = B.ue()? + 1;
	B.skip(8)?;
	for _ in 0..CpbCnt {
		B.ue()?;
		B.ue()?;
		B.skip(1)?;
	}
	B.skip(20)

}

fn vui(B: &mut BitReader, Sar: &mut (u16, u16)) -> Result<Option<(u8, u8)>> {

	if B.flag()? {
		let Idc = B.bits(8)? as usize;
		if Idc == 255 {
			*Sar = (B.bits(16)? as u16, B.bits(16)? as u16);
		} else if let Some(&S) = SAR.get(Idc) {
			*Sar = S;
		}
	}
	if B.flag()? {
		B.skip(1)?;
	}
	if B.flag()? {
		B.skip(4)?;
		if B.flag()? {
			B.skip(24)?;
		}
	}
	if B.flag()? {
		B.ue()?;
		B.ue()?;
	}
	if B.flag()? {
		B.skip(32)?;
		B.skip(32)?;
		B.skip(1)?;
	}
	let NalHrd = B.flag()?;
	if NalHrd {
		hrd(B)?;
	}
	let VclHrd = B.flag()?;
	if VclHrd {
		hrd(B)?;
	}
	if NalHrd || VclHrd {
		B.skip(1)?;
	}
	B.skip(1)?;
	if !B.flag()? {
		return Ok(None);
	}
	B.skip(1)?;
	for _ in 0..4 {
		B.ue()?;
	}
	let Reorder = B.ue()?;
	let Dpb = B.ue()?;
	Ok(Some((Reorder.min(255) as u8, Dpb.min(255) as u8)))

}

pub fn sps(B: &mut BitReader) -> Result<Sps> {

	let mut S = Sps { profile_idc: B.bits(8)? as u8, constraint_flags: B.bits(8)? as u8, level_idc: B.bits(8)? as u8, id: B.ue()?.min(255) as u8, chroma_format_idc: 1, bit_depth_luma: 8, bit_depth_chroma: 8, ..Default::default() };
	if S.id > 31 {
		return Err(Error::Invalid("SPS id out of range"));
	}
	if matches!(S.profile_idc, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
		S.chroma_format_idc = B.ue()?.min(3) as u8;
		if S.chroma_format_idc == 3 {
			S.separate_colour_plane = B.flag()?;
		}
		S.bit_depth_luma = 8 + B.ue()?.min(6) as u8;
		S.bit_depth_chroma = 8 + B.ue()?.min(6) as u8;
		S.transform_bypass = B.flag()?;
		if B.flag()? {
			S.scaling = Some(scaling_spec(B, if S.chroma_format_idc != 3 { 8 } else { 12 })?);
		}
	}
	S.log2_max_frame_num = 4 + B.ue()?.min(12) as u8;
	S.poc_type = B.ue()?.min(3) as u8;
	match S.poc_type {
		0 => S.log2_max_poc_lsb = 4 + B.ue()?.min(12) as u8,
		1 => {
			S.delta_pic_order_always_zero = B.flag()?;
			S.offset_for_non_ref_pic = B.se()?;
			S.offset_for_top_to_bottom_field = B.se()?;
			let N = B.ue()?;
			if N > 255 {
				return Err(Error::Invalid("num_ref_frames_in_pic_order_cnt_cycle"));
			}
			for _ in 0..N {
				S.offset_for_ref_frame.push(B.se()?);
			}
		}
		2 => {}
		_ => return Err(Error::Invalid("pic_order_cnt_type")),
	}
	S.max_num_ref_frames = B.ue()?.min(255) as u8;
	S.gaps_in_frame_num_allowed = B.flag()?;
	S.width_mbs = B.ue()? + 1;
	let MapUnits = B.ue()? + 1;
	S.frame_mbs_only = B.flag()?;
	S.height_mbs = MapUnits * if S.frame_mbs_only { 1 } else { 2 };
	if !S.frame_mbs_only {
		S.mbaff = B.flag()?;
	}
	if S.width_mbs > 1024 || S.height_mbs > 1024 {
		return Err(Error::Invalid("picture size"));
	}
	S.direct_8x8_inference = B.flag()?;
	if B.flag()? {
		let (L, R, t, Bo) = (B.ue()?, B.ue()?, B.ue()?, B.ue()?);
		let (Ux, Uy) = if S.chroma_format_idc == 0 { (1, 2 - S.frame_mbs_only as u32) } else { (2, 2 * (2 - S.frame_mbs_only as u32)) };
		S.crop = (L * Ux, R * Ux, t * Uy, Bo * Uy);
		let (W, h) = S.coded_size();
		if S.crop.0 + S.crop.1 >= W || S.crop.2 + S.crop.3 >= h {
			return Err(Error::Invalid("cropping rectangle"));
		}
	}
	if B.flag()? {
		if let Ok(Some((Reorder, Dpb))) = vui(B, &mut S.sar) {
			S.max_num_reorder_frames = Some(Reorder);
			S.max_dec_frame_buffering = Some(Dpb);
		}
	}
	Ok(S)

}

#[derive(Debug, Clone, Default)]
pub struct Pps {
	pub id: u8,
	pub sps_id: u8,
	pub entropy_coding_mode: bool,
	pub bottom_field_pic_order_in_frame_present: bool,
	pub num_ref_idx_l0_default: u8,
	pub num_ref_idx_l1_default: u8,
	pub weighted_pred: bool,
	pub weighted_bipred_idc: u8,
	pub pic_init_qp_minus26: i8,
	pub pic_init_qs_minus26: i8,
	pub chroma_qp_index_offset: i8,
	pub second_chroma_qp_index_offset: i8,
	pub deblocking_filter_control_present: bool,
	pub constrained_intra_pred: bool,
	pub redundant_pic_cnt_present: bool,
	pub transform_8x8_mode: bool,
	pub scaling: Option<ScalingSpec>,
}

pub fn pps(B: &mut BitReader, ChromaFormatIdcOf: impl Fn(u8) -> u8) -> Result<Pps> {

	let Id = B.ue()?;
	let SpsId = B.ue()?;
	if Id > 255 || SpsId > 31 {
		return Err(Error::Invalid("PPS id out of range"));
	}
	let mut P = Pps { id: Id as u8, sps_id: SpsId as u8, ..Default::default() };
	P.entropy_coding_mode = B.flag()?;
	P.bottom_field_pic_order_in_frame_present = B.flag()?;
	if B.ue()? > 0 {
		return Err(Error::Unsupported("H.264 slice groups (FMO)"));
	}
	P.num_ref_idx_l0_default = (B.ue()? + 1).min(32) as u8;
	P.num_ref_idx_l1_default = (B.ue()? + 1).min(32) as u8;
	P.weighted_pred = B.flag()?;
	P.weighted_bipred_idc = B.bits(2)? as u8;
	P.pic_init_qp_minus26 = B.se()? as i8;
	P.pic_init_qs_minus26 = B.se()? as i8;
	P.chroma_qp_index_offset = B.se()? as i8;
	P.deblocking_filter_control_present = B.flag()?;
	P.constrained_intra_pred = B.flag()?;
	P.redundant_pic_cnt_present = B.flag()?;
	P.second_chroma_qp_index_offset = P.chroma_qp_index_offset;
	if B.more_rbsp_data() {
		P.transform_8x8_mode = B.flag()?;
		if B.flag()? {
			let N = 6 + if ChromaFormatIdcOf(P.sps_id) != 3 { 2 } else { 6 } * P.transform_8x8_mode as usize;
			P.scaling = Some(scaling_spec(B, N)?);
		}
		P.second_chroma_qp_index_offset = B.se()? as i8;
	}
	Ok(P)

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mmco {
	ShortUnused { diff_minus1: u32 },
	LongUnused { long_term_pic_num: u32 },
	ShortToLong { diff_minus1: u32, long_term_frame_idx: u32 },
	MaxLongIdx { plus1: u32 },
	Clear,
	CurrentToLong { long_term_frame_idx: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SliceHeader {
	pub nal_unit_type: u8,
	pub nal_ref_idc: u8,
	pub first_mb: u32,
	pub slice_type: u8,
	pub pps_id: u8,
	pub frame_num: u32,
	pub field_pic: bool,
	pub bottom_field: bool,
	pub idr_pic_id: u32,
	pub poc_lsb: u32,
	pub delta_poc_bottom: i32,
	pub delta_poc: [i32; 2],
	pub redundant_pic_cnt: u32,
	pub no_output_of_prior_pics: bool,
	pub long_term_reference: bool,
	pub adaptive_marking: bool,
	pub mmco: Vec<Mmco>,
}

impl SliceHeader {
	pub fn is_idr(&self) -> bool {
		self.nal_unit_type == nal_type::IDR
	}
	pub fn is_intra(&self) -> bool {
		matches!(self.slice_type, 2 | 4)
	}
}

pub fn is_new_picture(A: &SliceHeader, B: &SliceHeader) -> bool {
	A.frame_num != B.frame_num
		|| A.pps_id != B.pps_id
		|| A.field_pic != B.field_pic
		|| A.bottom_field != B.bottom_field
		|| (A.nal_ref_idc != B.nal_ref_idc && (A.nal_ref_idc == 0 || B.nal_ref_idc == 0))
		|| A.poc_lsb != B.poc_lsb
		|| A.delta_poc_bottom != B.delta_poc_bottom
		|| A.delta_poc != B.delta_poc
		|| A.is_idr() != B.is_idr()
		|| (A.is_idr() && A.idr_pic_id != B.idr_pic_id)
}

pub fn slice_header<'a>(B: &mut BitReader, NalUnitType: u8, NalRefIdc: u8, PpsOf: impl Fn(u8) -> Option<&'a Pps>, SpsOf: impl Fn(u8) -> Option<&'a Sps>) -> Result<SliceHeader> {

	let mut h = SliceHeader { nal_unit_type: NalUnitType, nal_ref_idc: NalRefIdc, ..Default::default() };
	h.first_mb = B.ue()?;
	let St = B.ue()?;
	if St > 9 {
		return Err(Error::Invalid("slice_type"));
	}
	h.slice_type = (St % 5) as u8;
	let PpsId = B.ue()?;
	let Pps = PpsOf(PpsId.min(255) as u8).ok_or(Error::Invalid("slice refers to a missing PPS"))?;
	let Sps = SpsOf(Pps.sps_id).ok_or(Error::Invalid("slice refers to a missing SPS"))?;
	h.pps_id = PpsId as u8;
	if Sps.separate_colour_plane {
		B.skip(2)?;
	}
	h.frame_num = B.bits(Sps.log2_max_frame_num as u32)?;
	if !Sps.frame_mbs_only {
		h.field_pic = B.flag()?;
		if h.field_pic {
			h.bottom_field = B.flag()?;
		}
	}
	if h.is_idr() {
		h.idr_pic_id = B.ue()?;
	}
	if Sps.poc_type == 0 {
		h.poc_lsb = B.bits(Sps.log2_max_poc_lsb as u32)?;
		if Pps.bottom_field_pic_order_in_frame_present && !h.field_pic {
			h.delta_poc_bottom = B.se()?;
		}
	}
	if Sps.poc_type == 1 && !Sps.delta_pic_order_always_zero {
		h.delta_poc[0] = B.se()?;
		if Pps.bottom_field_pic_order_in_frame_present && !h.field_pic {
			h.delta_poc[1] = B.se()?;
		}
	}
	if Pps.redundant_pic_cnt_present {
		h.redundant_pic_cnt = B.ue()?;
	}
	let (PLike, BSlice) = (matches!(h.slice_type, 0 | 3 | 1), h.slice_type == 1);
	let (mut N0, mut N1) = (Pps.num_ref_idx_l0_default as u32, Pps.num_ref_idx_l1_default as u32);
	if BSlice {
		B.skip(1)?;
	}
	if PLike {
		if B.flag()? {
			N0 = B.ue()? + 1;
			if BSlice {
				N1 = B.ue()? + 1;
			}
		}
		if N0 > 32 || N1 > 32 {
			return Err(Error::Invalid("num_ref_idx_active"));
		}
		for List in 0..(1 + BSlice as usize) {
			let _ = List;
			if B.flag()? {
				loop {
					let Idc = B.ue()?;
					match Idc {
						0..=2 => {
							B.ue()?;
						}
						3 => break,
						_ => return Err(Error::Invalid("modification_of_pic_nums_idc")),
					}
				}
			}
		}
		if (Pps.weighted_pred && matches!(h.slice_type, 0 | 3)) || (Pps.weighted_bipred_idc == 1 && BSlice) {
			B.ue()?;
			let Chroma = Sps.chroma_format_idc != 0 && !Sps.separate_colour_plane;
			if Chroma {
				B.ue()?;
			}
			for List in 0..(1 + BSlice as usize) {
				for _ in 0..(if List == 0 { N0 } else { N1 }) {
					if B.flag()? {
						B.se()?;
						B.se()?;
					}
					if Chroma && B.flag()? {
						for _ in 0..4 {
							B.se()?;
						}
					}
				}
			}
		}
	}
	if NalRefIdc != 0 {
		if h.is_idr() {
			h.no_output_of_prior_pics = B.flag()?;
			h.long_term_reference = B.flag()?;
		} else {
			h.adaptive_marking = B.flag()?;
			if h.adaptive_marking {
				loop {
					let Op = B.ue()?;
					h.mmco.push(match Op {
						0 => break,
						1 => Mmco::ShortUnused { diff_minus1: B.ue()? },
						2 => Mmco::LongUnused { long_term_pic_num: B.ue()? },
						3 => {
							let DiffMinus1 = B.ue()?;
							Mmco::ShortToLong { diff_minus1: DiffMinus1, long_term_frame_idx: B.ue()? }
						}
						4 => Mmco::MaxLongIdx { plus1: B.ue()? },
						5 => Mmco::Clear,
						6 => Mmco::CurrentToLong { long_term_frame_idx: B.ue()? },
						_ => return Err(Error::Invalid("memory_management_control_operation")),
					});
					if h.mmco.len() > 66 {
						return Err(Error::Invalid("too many memory management operations"));
					}
				}
			}
		}
	}
	Ok(h)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn default_lists_are_complete() {

		assert_eq!(DEFAULT_8X8_INTRA.len(), 64);
		assert_eq!(DEFAULT_8X8_INTER.len(), 64);
		assert_eq!(*DEFAULT_8X8_INTRA.last().unwrap(), 42);
		assert_eq!(*DEFAULT_8X8_INTER.last().unwrap(), 35);

	}

	#[test]
	fn fallback_rules() {

		let mut Lists = vec![ListSpec::Absent; 8];
		Lists[0] = ListSpec::Explicit(vec![7; 16]);
		let S = ScalingSpec { lists: Lists };
		let M = S.resolve(&Matrices::defaults());
		assert_eq!(M.l4[0], [7; 16]);
		assert_eq!(M.l4[2], [7; 16]);
		assert_eq!(M.l4[3], DEFAULT_4X4_INTER);
		assert_eq!(M.l4[5], DEFAULT_4X4_INTER);
		assert_eq!(M.l8[0], DEFAULT_8X8_INTRA);

	}
}
