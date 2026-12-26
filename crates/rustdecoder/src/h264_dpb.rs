use std::collections::VecDeque;

use crate::dpb::{OutFrame, RefMark};
use crate::h264::{Mmco, SliceHeader, Sps};
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct Pic {
	pub surface: usize,
	pub frame_num: u32,
	pub top_poc: i32,
	pub bottom_poc: i32,
	pub pts: i64,
	pub marks: [RefMark; 2],
	pub fields: u8,
	pub long_idx: u32,
	pub needed_for_output: bool,
}

impl Pic {
	pub fn poc(&self) -> i32 {
		match self.fields {
			1 => self.top_poc,
			2 => self.bottom_poc,
			_ => self.top_poc.min(self.bottom_poc),
		}
	}

	pub fn is_ref(&self) -> bool {
		self.marks.iter().any(|&M| M != RefMark::Unused)
	}

	pub fn mark(&self) -> RefMark {
		if self.marks.contains(&RefMark::Long) {
			RefMark::Long
		} else if self.marks.contains(&RefMark::Short) {
			RefMark::Short
		} else {
			RefMark::Unused
		}
	}

	fn set_marks(&mut self, Which: Sel, M: RefMark) {
		match Which {
			Sel::Field(F) => self.marks[F] = M,
			Sel::Frame => self.marks = [M, M],
		}
	}

	fn drop_marked(&mut self, From: RefMark) {
		for M in &mut self.marks {
			if *M == From {
				*M = RefMark::Unused;
			}
		}
	}
}

#[derive(Debug, Clone, Copy)]
enum Sel {
	Field(usize),
	Frame,
}

#[derive(Debug, Clone, Copy)]
pub struct Started {
	pub top_poc: i32,
	pub bottom_poc: i32,
	pub field: bool,
	pub bottom: bool,
	pub second_of: Option<usize>,
	frame_num_offset: i32,
	poc_msb: i32,
}

pub struct Dpb {
	pics: Vec<Pic>,
	pool: usize,
	started: bool,
	prev_poc_msb: i32,
	prev_poc_lsb: i32,
	prev_frame_num: u32,
	prev_frame_num_offset: i32,
	prev_ref_frame_num: u32,
	ready: VecDeque<OutFrame>,
	held: Option<usize>,
	open: Option<usize>,
	open_ref: bool,
	open_size: usize,
	open_reorder: Option<u8>,
}

impl Dpb {
	pub fn new(Pool: usize) -> Self {
		Self {
			pics: Vec::new(),
			pool: Pool,
			started: false,
			prev_poc_msb: 0,
			prev_poc_lsb: 0,
			prev_frame_num: 0,
			prev_frame_num_offset: 0,
			prev_ref_frame_num: 0,
			ready: VecDeque::new(),
			held: None,
			open: None,
			open_ref: false,
			open_size: 1,
			open_reorder: None,
		}
	}

	pub fn ref_pics(&self) -> Vec<&Pic> {
		self.pics.iter().filter(|P| P.is_ref()).collect()
	}

	pub fn alloc(&self) -> Option<usize> {
		(0..self.pool).find(|&S| !self.pics.iter().any(|P| P.surface == S) && !self.ready.iter().any(|F| F.surface == S) && self.held != Some(S))
	}

	pub fn release_held(&mut self) {
		self.held = None;
	}

	pub fn next_output(&mut self) -> Option<OutFrame> {

		let F = self.ready.pop_front()?;
		self.held = Some(F.surface);
		Some(F)

	}

	pub fn has_output(&self) -> bool {
		!self.ready.is_empty()
	}

	pub fn end_of_sequence(&mut self) {}

	fn bump(&mut self) -> bool {

		let Some(I) = self.pics.iter().enumerate().filter(|(_, P)| P.needed_for_output).min_by_key(|(_, P)| P.poc()).map(|(I, _)| I) else {
			return false;
		};
		let P = &mut self.pics[I];
		P.needed_for_output = false;
		let F = OutFrame { surface: P.surface, poc: P.poc(), pts: P.pts };
		if !P.is_ref() {
			self.pics.remove(I);
		}
		self.ready.push_back(F);
		true

	}

	fn remove_unused(&mut self) {
		self.pics.retain(|P| P.needed_for_output || P.is_ref());
	}

	fn settle(&mut self, Size: usize, Reorder: Option<u8>) {

		while self.pics.len() > Size {
			if !self.bump() {
				break;
			}
		}
		if let Some(Reorder) = Reorder {
			while self.waiting() > Reorder as usize && self.bump() {}
		}

	}

	fn close_open(&mut self) {
		if self.open.take().is_some() {
			self.settle(self.open_size, self.open_reorder);
		}
	}

	pub fn flush(&mut self) {

		self.close_open();
		while self.bump() {}
		self.remove_unused();

	}

	fn waiting(&self) -> usize {
		self.pics.iter().filter(|P| P.needed_for_output).count()
	}

	pub fn start_picture(&mut self, Sh: &SliceHeader, Sps: &Sps) -> Result<Option<Started>> {

		let Idr = Sh.is_idr();
		if !self.started && !Idr && !Sh.is_intra() {
			return Ok(None);
		}
		let mut SecondOf = None;
		if let Some(Surface) = self.open {
			let Parity = 1 + Sh.bottom_field as u8;
			let Pairs = self.pics.iter().any(|P| P.surface == Surface && P.fields == 3 - Parity && P.frame_num == Sh.frame_num);
			if Pairs && Sh.field_pic && !Idr && (Sh.nal_ref_idc != 0) == self.open_ref {
				SecondOf = Some(Surface);
			} else {
				self.close_open();
			}
		}
		let MaxFrameNum = 1i32 << Sps.log2_max_frame_num;
		if self.started && !Idr && Sh.frame_num != self.prev_ref_frame_num && Sh.frame_num != (self.prev_ref_frame_num + 1) % MaxFrameNum as u32 {
			return Err(Error::Unsupported("H.264 frame_num gap (lost or dropped pictures)"));
		}
		let FrameNumOffset = if Idr {
			0
		} else if self.prev_frame_num > Sh.frame_num {
			self.prev_frame_num_offset + MaxFrameNum
		} else {
			self.prev_frame_num_offset
		};
		let (Top, Bottom, Msb) = match Sps.poc_type {
			0 => {
				let (PrevMsb, PrevLsb) = if Idr || !self.started { (0, 0) } else { (self.prev_poc_msb, self.prev_poc_lsb) };
				let MaxLsb = 1i32 << Sps.log2_max_poc_lsb;
				let Lsb = Sh.poc_lsb as i32;
				let Msb = if Lsb < PrevLsb && PrevLsb - Lsb >= MaxLsb / 2 {
					PrevMsb + MaxLsb
				} else if Lsb > PrevLsb && Lsb - PrevLsb > MaxLsb / 2 {
					PrevMsb - MaxLsb
				} else {
					PrevMsb
				};
				let Top = Msb + Lsb;
				(Top, if Sh.field_pic { Top } else { Top + Sh.delta_poc_bottom }, Msb)
			}
			1 => {
				let N = Sps.offset_for_ref_frame.len() as i32;
				let mut Abs = if N != 0 { FrameNumOffset + Sh.frame_num as i32 } else { 0 };
				if Sh.nal_ref_idc == 0 && Abs > 0 {
					Abs -= 1;
				}
				let mut Expected = 0i32;
				if Abs > 0 {
					let PerCycle: i32 = Sps.offset_for_ref_frame.iter().sum();
					let Cycle = (Abs - 1) / N;
					let InCycle = ((Abs - 1) % N) as usize;
					Expected = Cycle * PerCycle + Sps.offset_for_ref_frame[..=InCycle].iter().sum::<i32>();
				}
				if Sh.nal_ref_idc == 0 {
					Expected += Sps.offset_for_non_ref_pic;
				}
				if !Sh.field_pic {
					let Top = Expected + Sh.delta_poc[0];
					(Top, Top + Sps.offset_for_top_to_bottom_field + Sh.delta_poc[1], 0)
				} else if Sh.bottom_field {
					let B = Expected + Sps.offset_for_top_to_bottom_field + Sh.delta_poc[0];
					(B, B, 0)
				} else {
					let t = Expected + Sh.delta_poc[0];
					(t, t, 0)
				}
			}
			_ => {
				let t = if Idr {
					0
				} else if Sh.nal_ref_idc == 0 {
					2 * (FrameNumOffset + Sh.frame_num as i32) - 1
				} else {
					2 * (FrameNumOffset + Sh.frame_num as i32)
				};
				(t, t, 0)
			}
		};
		if Idr {
			for P in &mut self.pics {
				P.marks = [RefMark::Unused; 2];
			}
		}
		Ok(Some(Started { top_poc: Top, bottom_poc: Bottom, field: Sh.field_pic, bottom: Sh.bottom_field, second_of: SecondOf, frame_num_offset: FrameNumOffset, poc_msb: Msb }))

	}

	fn find_short(&self, X: i32, Field: bool, Cur: usize, Wrap: &dyn Fn(&Pic) -> i32) -> Option<(usize, Sel)> {

		for (I, P) in self.pics.iter().enumerate() {
			if Field {
				for F in 0..2 {
					if P.marks[F] == RefMark::Short && 2 * Wrap(P) + (F == Cur) as i32 == X {
						return Some((I, Sel::Field(F)));
					}
				}
			} else if P.marks == [RefMark::Short; 2] && Wrap(P) == X {
				return Some((I, Sel::Frame));
			}
		}
		None

	}

	fn find_long(&self, N: u32, Field: bool, Cur: usize) -> Option<(usize, Sel)> {

		for (I, P) in self.pics.iter().enumerate() {
			if Field {
				for F in 0..2 {
					if P.marks[F] == RefMark::Long && 2 * P.long_idx + (F == Cur) as u32 == N {
						return Some((I, Sel::Field(F)));
					}
				}
			} else if P.marks == [RefMark::Long; 2] && P.long_idx == N {
				return Some((I, Sel::Frame));
			}
		}
		None

	}

	pub fn finish_picture(&mut self, Surface: usize, St: &Started, Sh: &SliceHeader, Sps: &Sps, Pts: i64) -> Result<()> {

		let Idr = Sh.is_idr();
		let IsRef = Sh.nal_ref_idc != 0;
		let Field = Sh.field_pic;
		let Cur = Sh.bottom_field as usize;
		let Second = St.second_of.is_some();
		let MaxFrameNum = 1i32 << Sps.log2_max_frame_num;
		let Wrap = |P: &Pic| -> i32 {
			if P.frame_num > Sh.frame_num { P.frame_num as i32 - MaxFrameNum } else { P.frame_num as i32 }
		};
		let (mut Top, mut Bottom) = (St.top_poc, St.bottom_poc);
		let mut Mmco5 = false;
		let mut CurLong: Option<u32> = None;
		if IsRef {
			if Idr {
				if Sh.long_term_reference {
					CurLong = Some(0);
				}
			} else if !Sh.adaptive_marking {
				let FirstShort = Second && self.pics.iter().any(|P| P.surface == Surface && P.marks[1 - Cur] == RefMark::Short);
				if !FirstShort {
					let MaxRefs = (Sps.max_num_ref_frames as usize).max(1);
					while self.pics.iter().filter(|P| P.surface != Surface && P.is_ref()).count() >= MaxRefs {
						let Some(I) = self.pics.iter().enumerate().filter(|(_, P)| P.surface != Surface && P.marks.contains(&RefMark::Short)).min_by_key(|(_, P)| Wrap(P)).map(|(I, _)| I) else { break };
						self.pics[I].drop_marked(RefMark::Short);
					}
				}
			} else {
				let CurrPicNum = if Field { 2 * Sh.frame_num as i32 + 1 } else { Sh.frame_num as i32 };
				for Op in &Sh.mmco {
					match *Op {
						Mmco::ShortUnused { diff_minus1: DiffMinus1 } => {
							let X = CurrPicNum - (DiffMinus1 as i32 + 1);
							if let Some((I, Sel)) = self.find_short(X, Field, Cur, &Wrap) {
								self.pics[I].set_marks(Sel, RefMark::Unused);
							}
						}
						Mmco::LongUnused { long_term_pic_num: LongTermPicNum } => {
							if let Some((I, Sel)) = self.find_long(LongTermPicNum, Field, Cur) {
								self.pics[I].set_marks(Sel, RefMark::Unused);
							}
						}
						Mmco::ShortToLong { diff_minus1: DiffMinus1, long_term_frame_idx: LongTermFrameIdx } => {
							let X = CurrPicNum - (DiffMinus1 as i32 + 1);
							let Target = self.find_short(X, Field, Cur, &Wrap);
							for (I, P) in self.pics.iter_mut().enumerate() {
								if P.long_idx == LongTermFrameIdx && Some(I) != Target.map(|t| t.0) {
									P.drop_marked(RefMark::Long);
								}
							}
							if let Some((I, Sel)) = Target {
								self.pics[I].set_marks(Sel, RefMark::Long);
								self.pics[I].long_idx = LongTermFrameIdx;
							}
						}
						Mmco::MaxLongIdx { plus1: Plus1 } => {
							for P in &mut self.pics {
								if P.long_idx + 1 > Plus1 {
									P.drop_marked(RefMark::Long);
								}
							}
						}
						Mmco::Clear => {
							for P in &mut self.pics {
								P.marks = [RefMark::Unused; 2];
							}
							Mmco5 = true;
						}
						Mmco::CurrentToLong { long_term_frame_idx: LongTermFrameIdx } => {
							for P in &mut self.pics {
								if P.surface != Surface && P.long_idx == LongTermFrameIdx {
									P.drop_marked(RefMark::Long);
								}
							}
							CurLong = Some(LongTermFrameIdx);
						}
					}
				}
			}
		}
		if Mmco5 {
			if !Field {
				let t = Top.min(Bottom);
				Top -= t;
				Bottom -= t;
			} else if Sh.bottom_field {
				Bottom = 0;
			} else {
				Top = 0;
			}
		}

		self.prev_frame_num = if Mmco5 { 0 } else { Sh.frame_num };
		self.prev_frame_num_offset = if Mmco5 { 0 } else { St.frame_num_offset };
		if IsRef {
			self.prev_ref_frame_num = if Mmco5 { 0 } else { Sh.frame_num };
			if Mmco5 {
				self.prev_poc_msb = 0;
				self.prev_poc_lsb = if Field && Sh.bottom_field { 0 } else { Top };
			} else {
				self.prev_poc_msb = St.poc_msb;
				self.prev_poc_lsb = Sh.poc_lsb as i32;
			}
		}

		let Mark = if !IsRef {
			RefMark::Unused
		} else if CurLong.is_some() {
			RefMark::Long
		} else {
			RefMark::Short
		};

		if Second {
			if let Some(P) = self.pics.iter_mut().find(|P| P.surface == Surface) {
				P.marks[Cur] = Mark;
				P.fields = 3;
				if Cur == 1 {
					P.bottom_poc = Bottom;
				} else {
					P.top_poc = Top;
				}
				if let Some(L) = CurLong {
					P.long_idx = L;
				}
				if Mmco5 {
					P.frame_num = 0;
				}
			}
			self.open = None;
			self.settle(Sps.dpb_size(), Sps.max_num_reorder_frames);
			return Ok(());
		}

		if Idr || Mmco5 {
			if Idr && Sh.no_output_of_prior_pics && self.started {
				self.pics.clear();
				self.ready.clear();
			} else {
				self.flush();
			}
		}
		self.started = true;
		self.remove_unused();
		let mut Marks = [RefMark::Unused; 2];
		let Fields;
		if Field {
			Marks[Cur] = Mark;
			Fields = 1 << Cur;
		} else {
			Marks = [Mark; 2];
			Fields = 3;
		}
		let CurPic = Pic { surface: Surface, frame_num: if Mmco5 { 0 } else { Sh.frame_num }, top_poc: Top, bottom_poc: Bottom, pts: Pts, marks: Marks, fields: Fields, long_idx: CurLong.unwrap_or(0), needed_for_output: true };
		let Size = Sps.dpb_size();
		while self.pics.len() >= Size {
			if !IsRef && self.pics.iter().filter(|P| P.needed_for_output).all(|P| CurPic.poc() < P.poc()) {
				if Field {
					break;
				}
				self.ready.push_back(OutFrame { surface: Surface, poc: CurPic.poc(), pts: Pts });
				return Ok(());
			}
			if !self.bump() {
				return Err(Error::Invalid("decoded picture buffer overflow"));
			}
		}
		self.pics.push(CurPic);
		if Field {
			self.open = Some(Surface);
			self.open_ref = IsRef;
			self.open_size = Size;
			self.open_reorder = Sps.max_num_reorder_frames;
			return Ok(());
		}
		if let Some(Reorder) = Sps.max_num_reorder_frames {
			while self.waiting() > Reorder as usize && self.bump() {}
		}
		Ok(())

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::h264::nal_type;

	fn sps() -> Sps {
		Sps { log2_max_frame_num: 4, log2_max_poc_lsb: 4, max_num_ref_frames: 2, width_mbs: 40, height_mbs: 23, level_idc: 30, max_dec_frame_buffering: Some(3), max_num_reorder_frames: Some(1), ..Default::default() }
	}

	fn hdr(Idr: bool, RefIdc: u8, FrameNum: u32, Lsb: u32) -> SliceHeader {
		SliceHeader { nal_unit_type: if Idr { nal_type::IDR } else { 1 }, nal_ref_idc: RefIdc, frame_num: FrameNum, poc_lsb: Lsb, slice_type: if Idr { 2 } else { 0 }, ..Default::default() }
	}

	fn run(D: &mut Dpb, Sps: &Sps, Sh: &SliceHeader, Out: &mut Vec<i32>) {

		let St = D.start_picture(Sh, Sps).unwrap().unwrap();
		let S = D.alloc().unwrap();
		D.finish_picture(S, &St, Sh, Sps, 0).unwrap();
		while let Some(F) = D.next_output() {
			Out.push(F.poc);
			D.release_held();
		}

	}

	#[test]
	fn b_frames_come_out_in_order_and_poc_wraps() {

		let sps = sps();
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run(&mut D, &sps, &hdr(true, 3, 0, 0), &mut Out);
		let mut FrameNum = 0;
		for N in 1..40u32 {
			FrameNum = (FrameNum + 1) % 16;
			run(&mut D, &sps, &hdr(false, 2, FrameNum, (4 * N) & 15), &mut Out);
			run(&mut D, &sps, &hdr(false, 0, (FrameNum + 1) % 16, (4 * N - 2) & 15), &mut Out);
		}
		D.flush();
		while let Some(F) = D.next_output() {
			Out.push(F.poc);
			D.release_held();
		}
		let Want: Vec<i32> = std::iter::once(0).chain((1..40).flat_map(|N| [4 * N - 2, 4 * N])).collect();
		assert_eq!(Out, Want);

	}

	#[test]
	fn sliding_window_keeps_two_references() {

		let sps = sps();
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run(&mut D, &sps, &hdr(true, 3, 0, 0), &mut Out);
		for N in 1..6u32 {
			run(&mut D, &sps, &hdr(false, 2, N, 2 * N), &mut Out);
			assert!(D.ref_pics().len() <= 2);
		}
		let Nums: Vec<u32> = D.ref_pics().iter().map(|P| P.frame_num).collect();
		assert!(Nums.contains(&5) && Nums.contains(&4), "{Nums:?}");

	}

	#[test]
	fn frame_num_gap_is_reported() {

		let sps = sps();
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run(&mut D, &sps, &hdr(true, 3, 0, 0), &mut Out);
		assert!(D.start_picture(&hdr(false, 2, 3, 6), &sps).is_err());

	}

	#[test]
	fn poc_type_1_follows_the_cycle() {

		let Sps = Sps { poc_type: 1, offset_for_ref_frame: vec![2], offset_for_non_ref_pic: -1, ..sps() };
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run(&mut D, &Sps, &hdr(true, 3, 0, 0), &mut Out);
		let St = D.start_picture(&hdr(false, 2, 1, 0), &Sps).unwrap().unwrap();
		assert_eq!((St.top_poc, St.bottom_poc), (2, 2));
		let Sh = hdr(false, 2, 1, 0);
		let S = D.alloc().unwrap();
		D.finish_picture(S, &St, &Sh, &Sps, 0).unwrap();
		let St = D.start_picture(&hdr(false, 0, 2, 0), &Sps).unwrap().unwrap();
		assert_eq!(St.top_poc, 2 - 1);

	}

	#[test]
	fn long_term_marking_and_mmco5() {

		let Sps = Sps { max_num_ref_frames: 3, ..sps() };
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run(&mut D, &Sps, &hdr(true, 3, 0, 0), &mut Out);
		run(&mut D, &Sps, &hdr(false, 2, 1, 2), &mut Out);
		let mut Sh = hdr(false, 2, 2, 4);
		Sh.adaptive_marking = true;
		Sh.mmco = vec![Mmco::MaxLongIdx { plus1: 2 }, Mmco::ShortToLong { diff_minus1: 1, long_term_frame_idx: 0 }, Mmco::CurrentToLong { long_term_frame_idx: 1 }];
		run(&mut D, &Sps, &Sh, &mut Out);
		let Marks: Vec<(u32, RefMark, u32)> = D.ref_pics().iter().map(|P| (P.frame_num, P.mark(), P.long_idx)).collect();
		assert!(Marks.contains(&(0, RefMark::Long, 0)), "{Marks:?}");
		assert!(Marks.contains(&(1, RefMark::Short, 0)), "{Marks:?}");
		assert!(Marks.contains(&(2, RefMark::Long, 1)), "{Marks:?}");
		let mut Sh = hdr(false, 2, 3, 6);
		Sh.adaptive_marking = true;
		Sh.mmco = vec![Mmco::MaxLongIdx { plus1: 1 }];
		run(&mut D, &Sps, &Sh, &mut Out);
		assert!(!D.ref_pics().iter().any(|P| P.mark() == RefMark::Long && P.long_idx == 1));
		let mut Sh = hdr(false, 2, 4, 8);
		Sh.adaptive_marking = true;
		Sh.mmco = vec![Mmco::Clear];
		let Before = Out.len();
		run(&mut D, &Sps, &Sh, &mut Out);
		assert!(Out.len() > Before);
		let Refs = D.ref_pics();
		assert_eq!(Refs.len(), 1);
		assert_eq!((Refs[0].frame_num, Refs[0].poc()), (0, 0));

	}

	fn field(Idr: bool, RefIdc: u8, FrameNum: u32, Lsb: u32, Bottom: bool) -> SliceHeader {
		SliceHeader { field_pic: true, bottom_field: Bottom, ..hdr(Idr, RefIdc, FrameNum, Lsb) }
	}

	fn run_field(D: &mut Dpb, Sps: &Sps, Sh: &SliceHeader, Out: &mut Vec<i32>) -> usize {

		let St = D.start_picture(Sh, Sps).unwrap().unwrap();
		let S = St.second_of.unwrap_or_else(|| D.alloc().unwrap());
		D.finish_picture(S, &St, Sh, Sps, 0).unwrap();
		while let Some(F) = D.next_output() {
			Out.push(F.poc);
			D.release_held();
		}
		S

	}

	#[test]
	fn a_frame_comes_out_once_both_fields_are_decoded() {

		let Sps = Sps { max_num_reorder_frames: Some(0), ..sps() };
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		let A = run_field(&mut D, &Sps, &field(true, 3, 0, 0, false), &mut Out);
		assert!(Out.is_empty(), "the first field must not come out alone");
		let B = run_field(&mut D, &Sps, &field(false, 3, 0, 1, true), &mut Out);
		assert_eq!(A, B, "the second field goes into the surface of the first");
		assert_eq!(Out, vec![0]);
		let A = run_field(&mut D, &Sps, &field(false, 0, 1, 4, false), &mut Out);
		assert_eq!(Out.len(), 1);
		let B = run_field(&mut D, &Sps, &field(false, 0, 1, 5, true), &mut Out);
		assert_eq!(A, B);
		assert_eq!(Out, vec![0, 4]);

	}

	#[test]
	fn a_lone_field_comes_out_when_the_next_picture_is_not_its_second_field() {

		let Sps = Sps { max_num_reorder_frames: Some(0), ..sps() };
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run_field(&mut D, &Sps, &field(true, 3, 0, 0, false), &mut Out);
		run_field(&mut D, &Sps, &field(false, 3, 0, 1, true), &mut Out);
		let A = run_field(&mut D, &Sps, &field(false, 2, 1, 4, false), &mut Out);
		let B = run_field(&mut D, &Sps, &field(false, 2, 2, 8, false), &mut Out);
		assert_ne!(A, B);
		assert_eq!(Out, vec![0, 4]);
		D.flush();
		while let Some(F) = D.next_output() {
			Out.push(F.poc);
			D.release_held();
		}
		assert_eq!(Out, vec![0, 4, 8]);

	}

	#[test]
	fn sliding_window_counts_a_field_pair_as_one_reference() {

		let sps = sps();
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		for N in 0..5u32 {
			run_field(&mut D, &sps, &field(N == 0, 2, N, 4 * N, false), &mut Out);
			run_field(&mut D, &sps, &field(false, 2, N, 4 * N + 1, true), &mut Out);
			assert!(D.ref_pics().len() <= 2);
		}
		let mut Nums: Vec<u32> = D.ref_pics().iter().map(|P| P.frame_num).collect();
		Nums.sort();
		assert_eq!(Nums, vec![3, 4]);
		assert!(D.ref_pics().iter().all(|P| P.marks == [RefMark::Short; 2]));

	}

	#[test]
	fn a_memory_management_operation_can_drop_one_field() {

		let Sps = Sps { max_num_ref_frames: 3, ..sps() };
		let mut D = Dpb::new(8);
		let mut Out = Vec::new();
		run_field(&mut D, &Sps, &field(true, 3, 0, 0, false), &mut Out);
		run_field(&mut D, &Sps, &field(false, 3, 0, 1, true), &mut Out);
		run_field(&mut D, &Sps, &field(false, 2, 1, 4, false), &mut Out);
		let mut Sh = field(false, 2, 1, 5, true);
		Sh.adaptive_marking = true;
		Sh.mmco = vec![Mmco::ShortUnused { diff_minus1: 1 }];
		run_field(&mut D, &Sps, &Sh, &mut Out);
		let F0 = D.ref_pics().into_iter().find(|P| P.frame_num == 0).unwrap().marks;
		assert_eq!(F0, [RefMark::Short, RefMark::Unused]);
		let mut Sh = field(false, 2, 2, 8, false);
		Sh.adaptive_marking = true;
		Sh.mmco = vec![Mmco::ShortUnused { diff_minus1: 3 }];
		run_field(&mut D, &Sps, &Sh, &mut Out);
		assert!(!D.ref_pics().iter().any(|P| P.frame_num == 0));

	}
}
