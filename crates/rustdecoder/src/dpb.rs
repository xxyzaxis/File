use std::collections::VecDeque;

use crate::hevc::{NalHeader, Sps, nal_type};
use crate::slice::SliceHeader;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefMark {
	Unused,
	Short,
	Long,
}

#[derive(Debug, Clone)]
pub struct Pic {
	pub surface: usize,
	pub poc: i32,
	pub pts: i64,
	pub mark: RefMark,
	pub needed_for_output: bool,
	latency: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutFrame {
	pub surface: usize,
	pub poc: i32,
	pub pts: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct PicKind {
	pub nal_unit_type: u8,
	pub temporal_id: u8,
}

impl PicKind {
	pub fn new(N: &NalHeader) -> Self {
		Self { nal_unit_type: N.nal_unit_type, temporal_id: N.temporal_id }
	}
	pub fn is_irap(&self) -> bool {
		(nal_type::BLA_W_LP..=nal_type::RSV_IRAP_23).contains(&self.nal_unit_type)
	}
	pub fn is_idr(&self) -> bool {
		matches!(self.nal_unit_type, nal_type::IDR_W_RADL | nal_type::IDR_N_LP)
	}
	pub fn is_bla(&self) -> bool {
		(nal_type::BLA_W_LP..nal_type::IDR_W_RADL).contains(&self.nal_unit_type)
	}
	pub fn is_rasl(&self) -> bool {
		matches!(self.nal_unit_type, nal_type::RASL_N | nal_type::RASL_R)
	}
	pub fn is_radl(&self) -> bool {
		matches!(self.nal_unit_type, nal_type::RADL_N | nal_type::RADL_R)
	}
	pub fn is_sub_layer_non_ref(&self) -> bool {
		self.nal_unit_type <= 14 && self.nal_unit_type % 2 == 0
	}
}

#[derive(Debug, Clone, Default)]
pub struct RefSets {
	pub st_curr_before: Vec<usize>,
	pub st_curr_after: Vec<usize>,
	pub lt_curr: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Started {
	pub poc: i32,
	pub sets: RefSets,
}

pub struct Dpb {
	pics: Vec<Pic>,
	pool: usize,
	prev_tid0_poc: i32,
	started: bool,
	after_eos: bool,
	irap_no_rasl: bool,
	ready: VecDeque<OutFrame>,
	held: Option<usize>,
}

impl Dpb {
	pub fn new(Pool: usize) -> Self {
		Self { pics: Vec::new(), pool: Pool, prev_tid0_poc: 0, started: false, after_eos: false, irap_no_rasl: true, ready: VecDeque::new(), held: None }
	}

	pub fn ref_pics(&self) -> Vec<&Pic> {
		self.pics.iter().filter(|P| P.mark != RefMark::Unused).collect()
	}

	pub fn end_of_sequence(&mut self) {
		self.after_eos = true;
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

	fn bump(&mut self) -> bool {

		let Some(I) = self.pics.iter().enumerate().filter(|(_, P)| P.needed_for_output).min_by_key(|(_, P)| P.poc).map(|(I, _)| I) else {
			return false;
		};
		let P = &mut self.pics[I];
		P.needed_for_output = false;
		let F = OutFrame { surface: P.surface, poc: P.poc, pts: P.pts };
		if P.mark == RefMark::Unused {
			self.pics.remove(I);
		}
		self.ready.push_back(F);
		true

	}

	fn remove_unused(&mut self) {
		self.pics.retain(|P| P.needed_for_output || P.mark != RefMark::Unused);
	}

	pub fn flush(&mut self) {

		while self.bump() {}
		self.remove_unused();

	}

	fn waiting(&self) -> usize {
		self.pics.iter().filter(|P| P.needed_for_output).count()
	}

	fn latency_exceeded(&self, Sps: &Sps) -> bool {

		if Sps.max_latency_increase_plus1 == 0 {
			return false;
		}
		let Limit = Sps.max_num_reorder_pics as u32 + Sps.max_latency_increase_plus1 - 1;
		self.pics.iter().any(|P| P.needed_for_output && P.latency >= Limit)

	}

	pub fn start_picture(&mut self, Kind: PicKind, Sh: &SliceHeader, Sps: &Sps) -> Result<Option<Started>> {

		let Irap = Kind.is_irap();
		if !self.started && !Irap {
			return Ok(None);
		}
		let NoRasl = Irap && (Kind.is_idr() || Kind.is_bla() || !self.started || self.after_eos);
		if Irap {
			self.irap_no_rasl = NoRasl;
		} else if Kind.is_rasl() && self.irap_no_rasl {
			return Ok(None);
		}

		let MaxLsb = 1i32 << Sps.log2_max_poc_lsb;
		let Lsb = Sh.poc_lsb as i32;
		let Msb = if NoRasl {
			0
		} else {
			let PrevLsb = self.prev_tid0_poc & (MaxLsb - 1);
			let PrevMsb = self.prev_tid0_poc - PrevLsb;
			if Lsb < PrevLsb && PrevLsb - Lsb >= MaxLsb / 2 {
				PrevMsb + MaxLsb
			} else if Lsb > PrevLsb && Lsb - PrevLsb > MaxLsb / 2 {
				PrevMsb - MaxLsb
			} else {
				PrevMsb
			}
		};
		let Poc = Msb + Lsb;
		if Kind.temporal_id == 0 && !Kind.is_rasl() && !Kind.is_radl() && !Kind.is_sub_layer_non_ref() {
			self.prev_tid0_poc = Poc;
		}

		let mut Sets = RefSets::default();
		if NoRasl {
			for P in &mut self.pics {
				P.mark = RefMark::Unused;
			}
		} else if !Kind.is_idr() {
			self.mark_references(Sh, Poc, MaxLsb, &mut Sets)?;
		} else {
			for P in &mut self.pics {
				P.mark = RefMark::Unused;
			}
		}

		if NoRasl && self.started {
			if Sh.no_output_of_prior_pics {
				self.pics.clear();
				self.ready.clear();
			} else {
				self.flush();
			}
		} else {
			self.remove_unused();
			let MaxDec = Sps.max_dec_pic_buffering_minus1 as usize + 1;
			while (self.waiting() > Sps.max_num_reorder_pics as usize || self.latency_exceeded(Sps) || self.pics.len() >= MaxDec) && self.bump() {}
		}
		self.started = true;
		self.after_eos = false;
		Ok(Some(Started { poc: Poc, sets: Sets }))

	}

	fn mark_references(&mut self, Sh: &SliceHeader, Poc: i32, MaxLsb: i32, Sets: &mut RefSets) -> Result<()> {

		let mut Keep = vec![false; self.pics.len()];
		let mut Lt: Vec<(Option<usize>, bool)> = Vec::new();
		for L in &Sh.long_term {
			let mut V = L.poc_lsb as i32;
			if L.msb_present {
				V += Poc - L.delta_poc_msb_cycle as i32 * MaxLsb - (Poc & (MaxLsb - 1));
			}
			let Found = self.pics.iter().position(|P| P.mark != RefMark::Unused && if L.msb_present { P.poc == V } else { (P.poc & (MaxLsb - 1)) == V });
			Lt.push((Found, L.used_by_curr));
			if let Some(I) = Found {
				Keep[I] = true;
			}
		}
		for &(F, _) in &Lt {
			if let Some(I) = F {
				self.pics[I].mark = RefMark::Long;
			}
		}
		let St = &Sh.st_rps;
		let FindSt = |This: &Self, D: i32, Keep: &mut Vec<bool>| {
			let Want = Poc + D;
			let F = This.pics.iter().position(|P| P.mark == RefMark::Short && P.poc == Want);
			if let Some(I) = F {
				Keep[I] = true;
			}
			(F, Want)
		};
		let mut Before = Vec::new();
		let mut After = Vec::new();
		for (I, &D) in St.delta_poc_s0.iter().enumerate() {
			let (F, Want) = FindSt(self, D, &mut Keep);
			if St.used_s0[I] {
				Before.push((F, Want));
			}
		}
		for (I, &D) in St.delta_poc_s1.iter().enumerate() {
			let (F, Want) = FindSt(self, D, &mut Keep);
			if St.used_s1[I] {
				After.push((F, Want));
			}
		}
		for (I, P) in self.pics.iter_mut().enumerate() {
			if !Keep[I] {
				P.mark = RefMark::Unused;
			}
		}
		let Resolve = |This: &mut Self, F: Option<usize>, Want: i32, Mark: RefMark| -> Result<usize> {
			if let Some(I) = F {
				return Ok(This.pics[I].surface);
			}
			let Surface = This.alloc().ok_or(Error::Invalid("no free surface for a missing reference picture"))?;
			This.pics.push(Pic { surface: Surface, poc: Want, pts: 0, mark: Mark, needed_for_output: false, latency: 0 });
			Ok(Surface)
		};
		for (F, Want) in Before {
			let S = Resolve(self, F, Want, RefMark::Short)?;
			Sets.st_curr_before.push(S);
		}
		for (F, Want) in After {
			let S = Resolve(self, F, Want, RefMark::Short)?;
			Sets.st_curr_after.push(S);
		}
		for (I, (F, Used)) in Lt.into_iter().enumerate() {
			if Used {
				let L = &Sh.long_term[I];
				let mut V = L.poc_lsb as i32;
				if L.msb_present {
					V += Poc - L.delta_poc_msb_cycle as i32 * MaxLsb - (Poc & (MaxLsb - 1));
				}
				let S = Resolve(self, F, V, RefMark::Long)?;
				Sets.lt_curr.push(S);
			}
		}
		Ok(())

	}

	pub fn finish_picture(&mut self, Surface: usize, Poc: i32, Pts: i64, Output: bool, Sps: &Sps) {

		if Output {
			for P in &mut self.pics {
				if P.needed_for_output {
					P.latency += 1;
				}
			}
		}
		self.pics.push(Pic { surface: Surface, poc: Poc, pts: Pts, mark: RefMark::Short, needed_for_output: Output, latency: 0 });
		while (self.waiting() > Sps.max_num_reorder_pics as usize || self.latency_exceeded(Sps)) && self.bump() {}

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::hevc::StRps;

	fn sps() -> Sps {
		Sps { log2_max_poc_lsb: 4, max_dec_pic_buffering_minus1: 3, max_num_reorder_pics: 1, ..Default::default() }
	}

	fn header(Lsb: u32, Before: &[i32]) -> SliceHeader {
		SliceHeader {
			first_slice_segment_in_pic: true,
			no_output_of_prior_pics: false,
			pps_id: 0,
			slice_type: 0,
			pic_output: true,
			poc_lsb: Lsb,
			st_rps: StRps { delta_poc_s0: Before.to_vec(), used_s0: vec![true; Before.len()], ..Default::default() },
			st_rps_sps_idx: None,
			st_rps_bits: 0,
			st_rps_ref_num_delta_pocs: 0,
			long_term: Vec::new(),
		}
	}

	fn kind(t: u8) -> PicKind {
		PicKind { nal_unit_type: t, temporal_id: 0 }
	}

	#[test]
	fn poc_wraps_and_output_is_in_order() {

		let sps = sps();
		let mut D = Dpb::new(6);
		let mut Order = Vec::new();
		for N in 0..40i32 {
			let (K, Sh) = if N == 0 { (kind(nal_type::IDR_W_RADL), header(0, &[])) } else { (kind(1), header((N & 15) as u32, &[-1])) };
			let St = D.start_picture(K, &Sh, &sps).unwrap().unwrap();
			assert_eq!(St.poc, N);
			let S = D.alloc().unwrap();
			D.finish_picture(S, St.poc, N as i64, true, &sps);
			while let Some(F) = D.next_output() {
				Order.push(F.poc);
				D.release_held();
			}
		}
		D.flush();
		while let Some(F) = D.next_output() {
			Order.push(F.poc);
			D.release_held();
		}
		assert_eq!(Order, (0..40).collect::<Vec<_>>());

	}

	#[test]
	fn reordered_pictures_come_out_sorted() {

		let sps = sps();
		let mut D = Dpb::new(6);
		let mut Out = Vec::new();
		let Seq: [(i32, &[i32]); 5] = [(0, &[]), (2, &[-2]), (1, &[-1]), (4, &[-2]), (3, &[-1])];
		for (I, (Poc, Before)) in Seq.iter().enumerate() {
			let (K, Sh) = if I == 0 { (kind(nal_type::IDR_W_RADL), header(0, &[])) } else { (kind(1), header(*Poc as u32, Before)) };
			let St = D.start_picture(K, &Sh, &sps).unwrap().unwrap();
			let S = D.alloc().unwrap();
			D.finish_picture(S, St.poc, 0, true, &sps);
			while let Some(F) = D.next_output() {
				Out.push(F.poc);
				D.release_held();
			}
		}
		D.flush();
		while let Some(F) = D.next_output() {
			Out.push(F.poc);
			D.release_held();
		}
		assert_eq!(Out, [0, 1, 2, 3, 4]);

	}

	#[test]
	fn rasl_after_stream_start_cra_is_skipped() {

		let sps = sps();
		let mut D = Dpb::new(6);
		assert!(D.start_picture(kind(nal_type::CRA_NUT), &header(8, &[]), &sps).unwrap().is_some());
		assert!(D.start_picture(kind(nal_type::RASL_N), &header(6, &[-2]), &sps).unwrap().is_none());
		assert!(D.start_picture(kind(nal_type::RADL_N), &header(7, &[]), &sps).unwrap().is_some());

	}
}
